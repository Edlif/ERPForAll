// SPDX-License-Identifier: MIT OR Apache-2.0
//! Opt-in, disposable PostgreSQL benchmark; see docs/benchmarks/ledger-dimensions.md.
use super::dimensional_performance::{dimension, member};
use super::*;
use erp_orm::Command;
use serde_json::json;
use std::time::{Duration, Instant};

fn bill_count() -> usize {
    std::env::var("ERP_GL_BENCH_BILLS").map_or(250, |value| {
        let count: usize = value.parse().unwrap();
        assert!((20..=10_000).contains(&count));
        count
    })
}

async fn sample(native: bool, fanout: usize, bills: usize) -> Result<(), &'static str> {
    let (db, orm) = installed(&["account_reporting"], true).await;
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    let company = external(&mut tx, "base", "main_company").await;
    let context = Context::new().with_company_id(company);
    tx.rollback().await.unwrap();
    let mut tx = orm.begin_with(SUPERUSER_ID, context.clone()).await.unwrap();
    let co = tx
        .env()
        .records("res.company")
        .unwrap()
        .browse([company])
        .unwrap();
    co.write(
        &mut tx,
        RawVals::new().set_cell("native_bill_dimensions", Cell::Bool(native)),
    )
    .await
    .unwrap();
    let journal = external(&mut tx, "account", "journal_demo_purchase").await;
    let expense = external(&mut tx, "account", "account_demo_office_rent").await;
    let vendor = create(
        &mut tx,
        "res.partner",
        RawVals::new().set_cell("name", Cell::Str("Benchmark supplier".into())),
    )
    .await
    .int()
    .unwrap();
    let department = dimension(&mut tx, company, "Benchmark department").await;
    let project = dimension(&mut tx, company, "Benchmark project").await;
    let cohort = dimension(&mut tx, company, "Benchmark cohort").await;
    let fixture = member(&mut tx, company, cohort, "Benchmark cohort A", None).await;
    let mut depts = Vec::new();
    let mut projects = Vec::new();
    for n in 0..20 {
        depts.push(
            member(
                &mut tx,
                company,
                department,
                &format!("Bench department {n}"),
                None,
            )
            .await,
        );
        projects.push(
            member(
                &mut tx,
                company,
                project,
                &format!("Bench project {n}"),
                None,
            )
            .await,
        );
    }
    const LINES: usize = 4;
    let mut ids = Vec::new();
    let day = Date::from_ymd(2026, 10, 1).unwrap();
    for n in 0..bills {
        let lines = (0..LINES).map(|l| {
            let mut shares = serde_json::Map::new();
            for i in 0..fanout {
                let dep = depts[(n + l + i) % 20];
                let proj = projects[(n / 20 + l + 3 * i) % 20];
                shares.insert(format!("{dep},{proj},{fixture}"), json!(100 / fanout));
            }
            Command::create(
                RawVals::new()
                    .set_cell("name", Cell::Str("Allocated service".into()))
                    .set_cell("account_id", Cell::Id(expense))
                    .set_cell("quantity", Cell::Decimal(1.into()))
                    .set_cell("price_unit", Cell::Decimal(1_000_000.into()))
                    .set_cell("analytic_distribution", Cell::Json(json!(shares).into())),
            )
        });
        ids.extend(
            create(
                &mut tx,
                "account.move",
                RawVals::new()
                    .set_cell("move_type", Cell::Str("in_invoice".into()))
                    .set_cell("partner_id", Cell::Id(vendor))
                    .set_cell("journal_id", Cell::Id(journal))
                    .set_cell("invoice_date", Cell::Date(day))
                    .set_cell("date", Cell::Date(day))
                    .set_commands("invoice_line_ids", lines),
            )
            .await
            .ids(),
        );
    }
    tx.commit().await.unwrap();
    let start = Instant::now();
    for batch in ids.chunks(10) {
        let mut tx = orm.begin_with(SUPERUSER_ID, context.clone()).await.unwrap();
        tx.env()
            .records("account.move")
            .unwrap()
            .browse(batch.iter().copied())
            .unwrap()
            .call::<_, Value>(&mut tx, "action_post", ())
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let post_time = start.elapsed();

    // Separate transactions include rule compilation, query execution and result materialization.
    // Use the cohort to exclude existing analytic demo facts from the baseline. GL drills by account.
    let mut timings = Vec::new();
    for run in 0..33 {
        let start = Instant::now();
        let mut tx = orm.begin_with(SUPERUSER_ID, context.clone()).await.unwrap();
        let output: Value = if native {
            let domain = json!([
                ["account_id", "=", expense],
                ["date", "=", "2026-10-01"],
                [
                    "dimension_set_id",
                    "any",
                    [["member_ids", "any", [["account_id", "=", fixture]]]]
                ]
            ]);
            tx.env()
                .records("account.move.line")
                .unwrap()
                .call(
                    &mut tx,
                    "ledger_dimension_groups",
                    (domain.to_string(), department),
                )
                .await
                .unwrap()
        } else {
            tx.env()
                .records("account.analytic.line")
                .unwrap()
                .call(
                    &mut tx,
                    "analyse_dimensions",
                    (
                        department,
                        0_i64,
                        vec![fixture],
                        "2026-10-01".to_string(),
                        "2026-10-01".to_string(),
                    ),
                )
                .await
                .unwrap()
        };
        tx.rollback().await.unwrap();
        let elapsed = start.elapsed();
        if run >= 3 {
            timings.push(elapsed);
        }
        let Value::Json(data) = output else {
            return Err("Expected a JSON response from the dimension report.");
        };
        let groups = data[if native { "groups" } else { "cells" }]
            .as_array()
            .unwrap();
        let count: i64 = groups
            .iter()
            .map(|r| r[if native { "count" } else { "items" }].as_i64().unwrap())
            .sum();
        assert_eq!(count, i64::try_from(bills * LINES * fanout).unwrap());
        let money = |r: &serde_json::Value, field: &str| -> Decimal {
            r[field].as_str().unwrap().parse().unwrap()
        };
        let expense_total: Decimal = groups
            .iter()
            .map(|r| {
                if native {
                    money(r, "debit") - money(r, "credit")
                } else {
                    -money(r, "amount")
                }
            })
            .sum();
        assert_eq!(
            expense_total,
            Decimal::from(i64::try_from(bills * LINES).unwrap()) * Decimal::from(1_000_000)
        );
    }
    timings.sort_unstable();
    let p95: Duration = timings[(timings.len() * 95).div_ceil(100) - 1];
    println!(
        "{}",
        json!({"native":native,"fanout":fanout,"bills":bills,"commercial_lines_per_bill":LINES,
        "bills_per_second":bills as f64/post_time.as_secs_f64(),"report_p95_ms":p95.as_secs_f64()*1000.0})
    );
    drop(orm);
    db.cleanup().await.unwrap();
    Ok(())
}

#[test]
#[ignore = "opt-in release benchmark using disposable PostgreSQL databases"]
fn compare_ledger_fanout() {
    run(|| async {
        let bills = bill_count();
        for fanout in [1, 2, 5, 20] {
            for native in [false, true] {
                sample(native, fanout, bills).await.unwrap();
            }
        }
    });
}

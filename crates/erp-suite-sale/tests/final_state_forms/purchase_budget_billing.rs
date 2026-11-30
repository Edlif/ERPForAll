// SPDX-License-Identifier: MIT OR Apache-2.0
//! Full accounting evidence for a linked requisition, order, vendor bill and credit note.
use super::{installed, run};
use erp_sdk::prelude::*;
use erp_sdk::{Context, SUPERUSER_ID};

async fn create(tx: &mut Transaction, env: &Env, model: &str, fields: RawVals) -> Records {
    env.records(model)
        .unwrap()
        .create(tx, vec![fields])
        .await
        .unwrap()
}

async fn assigned(tx: &mut Transaction, lines: &[(i64, Decimal)], expected: (i64, i64, i64)) {
    for &(budget_line, share) in lines {
        let rows = tx.query("SELECT reserved_amount,committed_amount,practical_amount FROM account_budget_line WHERE id=$1", &[&budget_line]).await.unwrap();
        let actual: (Decimal, Decimal, Decimal) = (rows[0].get(0), rows[0].get(1), rows[0].get(2));
        assert_eq!(
            actual,
            (
                Decimal::from(expected.0) * share,
                Decimal::from(expected.1) * share,
                Decimal::from(expected.2) * share
            ),
            "budget line {budget_line}"
        );
    }
}

async fn document(
    tx: &mut Transaction,
    records: &Records,
    method: &'static str,
    model: &str,
) -> Records {
    let Value::Json(action) = records.call::<(), Value>(tx, method, ()).await.unwrap() else {
        panic!("expected document action for {method}")
    };
    assert_eq!(action["res_model"], model);
    records
        .env()
        .records(model)
        .unwrap()
        .browse([action["res_id"].as_i64().unwrap()])
        .unwrap()
}

#[test]
fn partial_invoice_post_reset_repost_credit_and_order_edit_keep_the_source_amounts_distinct() {
    procurement_to_ledger(false);
}

#[test]
fn parallel_department_and_project_follow_requisition_through_budget_bill_and_credit() {
    procurement_to_ledger(true);
}

#[test]
fn finance_reader_opens_the_operational_and_capital_analytic_forms() {
    run(async {
        let (_db, orm, reader) = installed().await;
        let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
        let company:i64=tx.query("SELECT res_id::int8 FROM ir_model_data WHERE module='base' AND name='main_company'",&[]).await.unwrap()[0].get(0);
        let groups = tx.query("SELECT res_id::int8 FROM ir_model_data WHERE module='account' AND name IN ('group_cost_center_controlling','group_asset_cip')", &[]).await.unwrap();
        assert_eq!(groups.len(), 2);
        tx.env()
            .records("res.users")
            .unwrap()
            .browse([reader.get()])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_commands(
                    "group_ids",
                    groups
                        .iter()
                        .map(|row| Command::link(RecId::from_real(row.get(0)).unwrap())),
                ),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);
        let mut view_tx = orm
            .begin_with(reader, Context::new().with_company_id(company))
            .await
            .unwrap();
        for (model, field) in [
            ("purchase.request.line", "analytic_distribution"),
            ("purchase.order.line", "analytic_distribution"),
            ("sale.order.line", "analytic_distribution"),
            ("account.budget.line", "dimension_account_ids"),
            ("account.asset", "analytic_distribution"),
            ("account.asset.settlement.rule", "analytic_distribution"),
            ("account.asset.settlement", "component_ids"),
        ] {
            let view = vec![Value::list([Value::False, Value::str("form")])];
            let Value::Json(compiled) = view_tx
                .env()
                .records(model)
                .unwrap()
                .call(
                    &mut view_tx,
                    "get_views",
                    (view, 1_u64, None::<erp_fields::ValueMap>),
                )
                .await
                .unwrap_or_else(|err| panic!("get_views {model}: {err}"))
            else {
                panic!("{model} must return a compiled form");
            };
            assert!(
                compiled.to_string().contains(field),
                "{model} form is missing {field}"
            );
        }
        view_tx.rollback().await.unwrap();
        drop(view_tx);
    });
}

fn procurement_to_ledger(parallel: bool) {
    run(async move {
        let (_db, orm, _) = installed().await;
        let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
        let company:i64=tx.query("SELECT res_id::int8 FROM ir_model_data WHERE module='base' AND name='main_company'",&[]).await.unwrap()[0].get(0);
        let env = tx.env().with_company(company).unwrap();
        let today = erp_addon_base::company_calendar::business_date(&mut tx, company)
            .await
            .unwrap();
        let unit:i64=tx.query("SELECT res_id::int8 FROM ir_model_data WHERE module='uom' AND name='product_uom_unit'",&[]).await.unwrap()[0].get(0);
        let text = |s: &str| Cell::Str(s.into());
        let dec = |n: i64| Cell::Decimal(n.into());
        let mut expense = 0;
        for (code, kind) in [("PR2100", "liability_payable"), ("PR6100", "expense")] {
            let acc = create(
                &mut tx,
                &env,
                "account.account",
                RawVals::new()
                    .set_cell("name", text(code))
                    .set_cell("code", text(code))
                    .set_cell("account_type", text(kind)),
            )
            .await;
            if kind == "expense" {
                expense = acc.ids()[0];
            }
        }
        let _journal = create(
            &mut tx,
            &env,
            "account.journal",
            RawVals::new()
                .set_cell("name", text("Procurement bills"))
                .set_cell("code", text("PRB"))
                .set_cell("type", text("purchase"))
                .set_cell("company_id", Cell::Id(company))
                .set_cell("default_account_id", Cell::Id(expense)),
        )
        .await;
        env.records("res.company")
            .unwrap()
            .browse([company])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_cell("allow_posted_reset", Cell::Bool(true)),
            )
            .await
            .unwrap();
        let vendor = create(
            &mut tx,
            &env,
            "res.partner",
            RawVals::new().set_cell("name", text("Budget supplier")),
        )
        .await;
        let service = create(
            &mut tx,
            &env,
            "product.product",
            RawVals::new()
                .set_cell("name", text("Budgeted service"))
                .set_cell("type", text("service"))
                .set_cell("uom_id", Cell::Id(unit)),
        )
        .await;
        let plan = create(
            &mut tx,
            &env,
            "account.analytic.plan",
            RawVals::new().set_cell("name", text("Departments")),
        )
        .await;
        let center = create(
            &mut tx,
            &env,
            "account.analytic.account",
            RawVals::new()
                .set_cell("name", text("Workshop"))
                .set_cell("code", text("PRCC"))
                .set_cell("plan_id", Cell::Id(plan.ids()[0]))
                .set_cell("company_id", Cell::Id(company)),
        )
        .await;
        let project = create(
            &mut tx,
            &env,
            "account.analytic.plan",
            RawVals::new().set_cell("name", text("Contract projects")),
        )
        .await;
        let assignment = create(
            &mut tx,
            &env,
            "account.analytic.account",
            RawVals::new()
                .set_cell("name", text("Workshop installation"))
                .set_cell("plan_id", Cell::Id(project.ids()[0]))
                .set_cell("company_id", Cell::Id(company)),
        )
        .await;
        let c = center.ids()[0];
        let a = assignment.ids()[0];
        let key = format!("{},{}", c.min(a), c.max(a));
        let distribution = if parallel {
            let other = create(
                &mut tx,
                &env,
                "account.analytic.account",
                RawVals::new()
                    .set_cell("name", text("Workshop maintenance"))
                    .set_cell("plan_id", Cell::Id(project.ids()[0]))
                    .set_cell("company_id", Cell::Id(company)),
            )
            .await
            .ids()[0];
            let second_key = format!("{},{}", c.min(other), c.max(other));
            Cell::Json(Arc::new(serde_json::json!({(key):60,(second_key):40})))
        } else {
            Cell::Null
        };
        let budget = create(
            &mut tx,
            &env,
            "account.budget",
            RawVals::new()
                .set_cell("name", text("Workshop operations"))
                .set_cell("company_id", Cell::Id(company))
                .set_cell("date_from", Cell::Date(Date::from_ymd(2000, 1, 1).unwrap()))
                .set_cell("date_to", Cell::Date(Date::from_ymd(2099, 12, 31).unwrap())),
        )
        .await;
        let budget_line = create(
            &mut tx,
            &env,
            "account.budget.line",
            RawVals::new()
                .set_cell("name", text("Service charges"))
                .set_cell("budget_id", Cell::Id(budget.ids()[0]))
                .set_cell("analytic_account_id", Cell::Id(center.ids()[0]))
                .set_cell("date_from", Cell::Date(Date::from_ymd(2000, 1, 1).unwrap()))
                .set_cell("date_to", Cell::Date(Date::from_ymd(2099, 12, 31).unwrap()))
                .set_cell("planned_amount", dec(2000)),
        )
        .await
        .ids()[0];
        let mut monitored = vec![(budget_line, Decimal::ONE)];
        if parallel {
            let project_budget = create(
                &mut tx,
                &env,
                "account.budget.line",
                RawVals::new()
                    .set_cell("name", text("Installation allocation"))
                    .set_cell("budget_id", Cell::Id(budget.ids()[0]))
                    .set_cell("analytic_account_id", Cell::Id(a))
                    .set_cell("date_from", Cell::Date(Date::from_ymd(2000, 1, 1).unwrap()))
                    .set_cell("date_to", Cell::Date(Date::from_ymd(2099, 12, 31).unwrap()))
                    .set_cell("planned_amount", dec(1200)),
            )
            .await;
            monitored.push((project_budget.ids()[0], Decimal::new(6, 1)));
        }
        budget
            .call::<(), ()>(&mut tx, "action_budget_validate", ())
            .await
            .unwrap();
        let request = create(
            &mut tx,
            &env,
            "purchase.request",
            RawVals::new().set_cell("vendor_id", Cell::Id(vendor.ids()[0])),
        )
        .await;
        create(
            &mut tx,
            &env,
            "purchase.request.line",
            RawVals::new()
                .set_cell("request_id", Cell::Id(request.ids()[0]))
                .set_cell("product_id", Cell::Id(service.ids()[0]))
                .set_cell("analytic_distribution", distribution.clone())
                .set_cell(
                    "analytic_account_id",
                    if parallel { Cell::Null } else { Cell::Id(c) },
                )
                .set_cell("price_unit", dec(100))
                .set_cell("product_qty", dec(10)),
        )
        .await;
        request
            .call::<(), ()>(&mut tx, "action_submit", ())
            .await
            .unwrap();
        request
            .call::<(), Value>(&mut tx, "action_approve", ())
            .await
            .unwrap();
        assigned(&mut tx, &monitored, (1000, 0, 0)).await;
        let po = document(&mut tx, &request, "action_create_rfq", "purchase.order").await;
        let po_line_id: i64 = tx
            .query(
                "SELECT id FROM purchase_order_line WHERE order_id=$1",
                &[&po.ids()[0]],
            )
            .await
            .unwrap()[0]
            .get(0);
        let po_line = env
            .records("purchase.order.line")
            .unwrap()
            .browse([po_line_id])
            .unwrap();
        assert_eq!(
            po_line
                .cell(&mut tx, "analytic_distribution")
                .await
                .unwrap(),
            distribution
        );
        if parallel {
            let error = tx
                .savepoint(async |tx| {
                    po_line
                        .write(
                            tx,
                            RawVals::new()
                                .set_cell("analytic_distribution", Cell::Null)
                                .set_cell("analytic_account_id", Cell::Id(c)),
                        )
                        .await?;
                    po.call::<(), ()>(tx, "button_confirm", ()).await
                })
                .await
                .unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains("must match the approved purchase request"),
                "{error}"
            );
        }
        po_line
            .write(
                &mut tx,
                RawVals::new()
                    .set_cell("product_qty", dec(4))
                    .set_cell("price_unit", dec(120)),
            )
            .await
            .unwrap();
        po.call::<(), ()>(&mut tx, "button_confirm", ())
            .await
            .unwrap();
        assigned(&mut tx, &monitored, (600, 480, 0)).await;
        let bill = document(&mut tx, &po, "action_create_vendor_bill", "account.move").await;
        let item:i64=tx.query("SELECT bill_line_id::int8 FROM purchase_direct_bill_line WHERE purchase_line_id=$1 AND bill_id=$2",&[&po_line_id,&bill.ids()[0]]).await.unwrap()[0].get(0);
        let billed = env
            .records("account.move.line")
            .unwrap()
            .browse([item])
            .unwrap();
        assert_eq!(
            billed.cell(&mut tx, "analytic_distribution").await.unwrap(),
            distribution
        );
        billed
            .write(&mut tx, RawVals::new().set_cell("quantity", dec(2)))
            .await
            .unwrap();
        bill.write(
            &mut tx,
            RawVals::new().set_cell("invoice_date", Cell::Date(today)),
        )
        .await
        .unwrap();
        bill.call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assigned(&mut tx, &monitored, (600, 240, 240)).await;
        let rows = tx.query("SELECT a.amount, (SELECT COUNT(*) FROM account_analytic_line_dimension d WHERE d.line_id=a.id)
            FROM account_analytic_line a WHERE a.move_line_id=$1 ORDER BY a.amount", &[&item]).await.unwrap();
        let facts: Vec<(Decimal, i64)> = rows.iter().map(|row| (row.get(0), row.get(1))).collect();
        if parallel {
            assert_eq!(facts, [(Decimal::from(-144), 2), (Decimal::from(-96), 2)]);
        } else {
            assert_eq!(facts, [(Decimal::from(-240), 1)]);
        }
        bill.call::<(), ()>(&mut tx, "button_draft", ())
            .await
            .unwrap();
        assigned(&mut tx, &monitored, (600, 480, 0)).await;
        bill.call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        po_line
            .write(&mut tx, RawVals::new().set_cell("product_qty", dec(5)))
            .await
            .unwrap();
        assigned(&mut tx, &monitored, (500, 360, 240)).await;
        let Value::Map(action) = bill
            .call::<(), Value>(&mut tx, "action_reverse", ())
            .await
            .unwrap()
        else {
            panic!("Expected credit note window action");
        };
        let Some(Value::Int(reverse_id)) = action.get("res_id") else {
            panic!("Expected credit note ID");
        };
        let reverse_id = *reverse_id;
        let credit = env
            .records("account.move")
            .unwrap()
            .browse([reverse_id])
            .unwrap();
        credit
            .call::<(), ()>(&mut tx, "action_post", ())
            .await
            .unwrap();
        assigned(&mut tx, &monitored, (500, 600, 0)).await;
        tx.rollback().await.unwrap();
    });
}

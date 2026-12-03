// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::unwrap_used, reason = "integration test fixtures")]
use erp_sdk::{Command, prelude::*};
use erp_testkit::Harness;

fn text(value: &str) -> Cell {
    Cell::Str(value.into())
}
fn amount(value: &str) -> Cell {
    Cell::Decimal(value.parse().unwrap())
}

async fn create(tx: &mut Transaction, env: &Env, model: &str, vals: RawVals) -> Result<i64> {
    Ok(env.records(model)?.create(tx, vec![vals]).await?.ids()[0])
}

async fn account(tx: &mut Transaction, env: &Env, code: &str, kind: &str) -> Result<i64> {
    create(
        tx,
        env,
        "account.account",
        RawVals::new()
            .set_cell("name", text(code))
            .set_cell("code", text(code))
            .set_cell("account_type", text(kind)),
    )
    .await
}

async fn settlement(tx: &mut Transaction, invoice: i64) -> Result<(i64, String)> {
    tx.flush().await?;
    let rows=tx.query("SELECT account_id::int8, balance::text FROM account_move_line WHERE move_id=$1 AND display_type='payment_term'", &[&invoice]).await?;
    assert_eq!(rows.len(), 1);
    Ok((rows[0].get(0), rows[0].get(1)))
}

#[tokio::test]
async fn partner_properties_by_company_and_reversal_keep_the_posted_control_account() {
    let h = Harness::builder([
        &erp_addon_base::ADDON,
        &erp_addon_web::ADDON,
        &erp_addon_uom::ADDON,
        &erp_addon_product::ADDON,
        &erp_addon_analytic::ADDON,
        &erp_addon_account::ADDON,
        &erp_data::model_data::ADDON,
    ])
    .policy(
        erp_testkit::FieldPolicy::new()
            .member(90211, ["base.group_user"])
            .member(
                1,
                [
                    "account.group_account_manager",
                    "account.group_account_user",
                    "base.group_user",
                ],
            ),
    )
    .with_decls([erp_data::ir_model_data_decl()])
    .require_core_tables(erp_addon_base::partner_hierarchy::core_tables())
    .require_sql_objects([&erp_addon_account::reconcile::history_guard::MANIFEST])
    .schema_sync_options(erp_testkit::SchemaSyncOptions::inline().lifecycle(true))
    .build()
    .await
    .unwrap();
    let mut tx = h.begin().await.unwrap();
    exercise(&mut tx).await.unwrap();
    tx.rollback().await.unwrap();
    drop(tx);
    h.cleanup().await.unwrap();
}

async fn exercise(tx: &mut Transaction) -> Result<()> {
    let system = tx.env().clone();
    for (module, name) in [
        ("base", "group_system"),
        ("base", "group_user"),
        ("base", "group_erp_manager"),
        ("account", "group_account_manager"),
        ("account", "group_account_user"),
        ("account", "group_account_readonly"),
    ] {
        let row=tx.query("INSERT INTO res_groups(name) VALUES (jsonb_build_object('en_US',$1::text)) RETURNING id::int8",&[&name]).await?;
        let group: i64 = row[0].get(0);
        tx.execute(
            "INSERT INTO ir_model_data(module,name,model,res_id) VALUES ($1,$2,'res.groups',$3)",
            &[&module, &name, &group],
        )
        .await?;
    }
    let currency = create(
        tx,
        &system,
        "res.currency",
        RawVals::new()
            .set_cell("name", text("USD"))
            .set_cell("symbol", text("$"))
            .set_cell("rounding", amount("0.01")),
    )
    .await?;
    let company = |name| {
        RawVals::new()
            .set_cell("name", text(name))
            .set_cell("currency_id", Cell::Id(currency))
    };
    let a = create(tx, &system, "res.company", company("Retail")).await?;
    let b = create(tx, &system, "res.company", company("Services")).await?;
    let env = system.with_company(a)?;
    let other = system.with_company(b)?;
    let ar = account(tx, &env, "1201", "asset_receivable").await?;
    let changed = account(tx, &env, "1202", "asset_receivable").await?;
    let payable = account(tx, &env, "2101", "liability_payable").await?;
    let foreign = account(tx, &other, "1201", "asset_receivable").await?;
    let income = account(tx, &env, "4010", "income").await?;
    let journal = create(
        tx,
        &env,
        "account.journal",
        RawVals::new()
            .set_cell("name", text("Sales"))
            .set_cell("code", text("SALE"))
            .set_cell("type", text("sale"))
            .set_cell("default_account_id", Cell::Id(income)),
    )
    .await?;
    let pid = create(
        tx,
        &env,
        "res.partner",
        RawVals::new()
            .set_cell("name", text("Customer"))
            .set_cell("is_company", Cell::Bool(true)),
    )
    .await?;
    let partner = env.records("res.partner")?.browse([pid])?;
    let prop = "property_account_receivable_id";
    for invalid in [foreign, payable] {
        let p = partner.clone();
        let rejected = tx
            .savepoint(async move |tx| {
                p.write(tx, RawVals::new().set_cell(prop, Cell::Id(invalid)))
                    .await
            })
            .await;
        assert!(
            rejected.is_err(),
            "foreign or wrong-type control account accepted"
        );
    }
    partner
        .write(
            tx,
            RawVals::new()
                .set_cell(prop, Cell::Id(ar))
                .set_cell("property_account_payable_id", Cell::Id(payable)),
        )
        .await?;
    let op = other.records("res.partner")?.browse([pid])?;
    op.write(tx, RawVals::new().set_cell(prop, Cell::Id(foreign)))
        .await?;
    assert_eq!(partner.cell(tx, prop).await?, Cell::Id(ar));
    assert_eq!(op.cell(tx, prop).await?, Cell::Id(foreign));
    let child = create(
        tx,
        &env,
        "res.partner",
        RawVals::new()
            .set_cell("name", text("Purchasing contact"))
            .set_cell("parent_id", Cell::Id(pid)),
    )
    .await?;
    assert_eq!(
        env.records("res.partner")?
            .browse([child])?
            .cell(tx, prop)
            .await?,
        Cell::Id(ar)
    );
    let ordinary = env
        .with_user(90211)
        .sudo(false)
        .records("res.partner")?
        .browse([pid])?;
    let rejected = ordinary
        .write(tx, RawVals::new().set_cell(prop, Cell::Null))
        .await
        .unwrap_err();
    assert!(
        rejected.to_string().contains("Only accounting users"),
        "{rejected}"
    );
    assert_eq!(partner.cell(tx, prop).await?, Cell::Id(ar));
    let day = Date::from_ymd(2026, 5, 18).unwrap();
    let vals = RawVals::new()
        .set_cell("move_type", text("out_invoice"))
        .set_cell("partner_id", Cell::Id(pid))
        .set_cell("journal_id", Cell::Id(journal))
        .set_cell("date", Cell::Date(day))
        .set_cell("invoice_date", Cell::Date(day))
        .set_commands(
            "invoice_line_ids",
            [Command::create(
                RawVals::new()
                    .set_cell("name", text("Service"))
                    .set_cell("quantity", amount("1"))
                    .set_cell("price_unit", amount("100"))
                    .set_cell("account_id", Cell::Id(income)),
            )],
        );
    let inv = create(tx, &env, "account.move", vals.clone()).await?;
    assert_eq!(settlement(tx, inv).await?.0, ar);
    let posted = env.records("account.move")?.browse([inv])?;
    posted.call::<_, ()>(tx, "action_post", ()).await?;
    partner
        .write(tx, RawVals::new().set_cell(prop, Cell::Id(changed)))
        .await?;
    let wizard = env
        .records("account.move.reversal")?
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("move_id", Cell::Id(inv))
                    .set_cell("date", Cell::Date(day))
                    .set_cell("refund_method", text("cancel")),
            ],
        )
        .await?;
    let action: Value = wizard.call(tx, "reverse_moves", ()).await?;
    let Value::Json(action) = action else {
        return Err(Error::invariant("Expected reversal action"));
    };
    let reversal = action["res_id"].as_i64().unwrap();
    let (selected, balance) = settlement(tx, reversal).await?;
    assert_eq!(selected, ar);
    assert_eq!(
        balance.parse::<Decimal>().unwrap(),
        "-100".parse::<Decimal>().unwrap()
    );
    let sums = tx
        .query(
            "SELECT COALESCE(sum(balance),0)=0 FROM account_move_line WHERE move_id=$1",
            &[&reversal],
        )
        .await?;
    assert!(sums[0].get::<_, bool>(0));
    let cleared = env
        .records("account.move.line")?
        .search(
            tx,
            &Domain::and([
                Domain::condition("move_id", Operator::In, vec![inv, reversal])?,
                Domain::condition("account_id", Operator::Eq, ar)?,
            ]),
        )
        .await?;
    assert_eq!(
        cleared.cells(tx, "reconciled").await?,
        vec![Cell::Bool(true), Cell::Bool(true)]
    );

    let halves = [0_i32, 30].map(|days| {
        Command::create(
            RawVals::new()
                .set_cell("value", text("percent"))
                .set_cell("value_amount", amount("50"))
                .set_cell("nb_days", Cell::Int(days)),
        )
    });
    let term = create(
        tx,
        &env,
        "account.payment.term",
        RawVals::new()
            .set_cell("name", text("Two instalments"))
            .set_commands("line_ids", halves),
    )
    .await?;
    let split = create(
        tx,
        &env,
        "account.move",
        vals.set_cell("invoice_payment_term_id", Cell::Id(term)),
    )
    .await?;
    let split_move = env.records("account.move")?.browse([split])?;
    split_move.call::<_, ()>(tx, "action_post", ()).await?;
    // A previously posted document may have used different control accounts per maturity.
    let parts=tx.query("SELECT id::int8 FROM account_move_line WHERE move_id=$1 AND display_type='payment_term' ORDER BY id",&[&split]).await?;
    assert_eq!(parts.len(), 2);
    let first: i64 = parts[0].get(0);
    tx.execute(
        "UPDATE account_move_line SET account_id=$1 WHERE id=$2",
        &[&ar, &first],
    )
    .await?;
    let wiz = env
        .records("account.move.reversal")?
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("move_id", Cell::Id(split))
                    .set_cell("date", Cell::Date(day)),
            ],
        )
        .await?;
    let err = wiz
        .call::<_, Value>(tx, "reverse_moves", ())
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("multiple settlement accounts"),
        "{err}"
    );
    Ok(())
}

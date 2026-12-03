// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;
use erp_testkit::Harness;
pub fn dec(n: &str) -> Decimal {
    n.parse().unwrap()
}
pub fn d(y: i32, m: u32, day: u32) -> Date {
    Date::from_ymd(y, m, day).unwrap()
}
pub async fn create(tx: &mut Transaction, env: &Env, model: &str, vals: RawVals) -> i64 {
    env.records(model)
        .unwrap()
        .create(tx, vec![vals])
        .await
        .unwrap()
        .ids()[0]
}

pub async fn external(tx: &mut Transaction, model: &str, name: &str, id: i64) {
    tx.execute(
        "INSERT INTO ir_model_data(module,name,model,res_id) VALUES ('historic', $1,$2,$3)",
        &[&name, &model, &id],
    )
    .await
    .unwrap();
}

pub async fn ledger() -> (Harness, Transaction, Env, i64, i64) {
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
            .member(1, ["account.group_account_manager", "base.group_user"]),
    )
    .with_decls([erp_data::ir_model_data_decl()])
    .require_sql_objects([&erp_addon_account::reconcile::history_guard::MANIFEST])
    .schema_sync_options(erp_testkit::SchemaSyncOptions::inline().lifecycle(true))
    .build()
    .await
    .unwrap();
    let mut tx = h.begin().await.unwrap();

    for (module, name) in [
        ("base", "group_system"),
        ("base", "group_user"),
        ("base", "group_erp_manager"),
        ("account", "group_account_manager"),
        ("account", "group_account_user"),
        ("account", "group_account_readonly"),
    ] {
        let label = format!("{module}.{name}");
        let id:i64=tx.query("INSERT INTO res_groups(name) VALUES (jsonb_build_object('en_US',$1::text)) RETURNING id::int8",&[&label]).await.unwrap()[0].get(0);
        tx.execute(
            "INSERT INTO ir_model_data(module,name,model,res_id) VALUES ($1,$2,'res.groups',$3)",
            &[&module, &name, &id],
        )
        .await
        .unwrap();
    }
    let system = tx.env().clone();
    let currency = create(
        &mut tx,
        &system,
        "res.currency",
        RawVals::new()
            .set_cell("name", Cell::Str("USD".into()))
            .set_cell("symbol", Cell::Str("$".into()))
            .set_cell("rounding", Cell::Decimal(dec("0.01"))),
    )
    .await;
    let company = create(
        &mut tx,
        &system,
        "res.company",
        RawVals::new()
            .set_cell("name", Cell::Str("Bank History".into()))
            .set_cell("currency_id", Cell::Id(currency)),
    )
    .await;
    let env = system.with_company(company).unwrap();
    (h, tx, env, currency, company)
}

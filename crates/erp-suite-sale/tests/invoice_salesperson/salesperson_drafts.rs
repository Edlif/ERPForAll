// SPDX-License-Identifier: MIT OR Apache-2.0
//! The setting that lets a salesperson draft invoices and down payments for Accounting.
use super::*;
use erp_addon_base::ir_config_setting::{read_values, write_values};
use erp_sdk::Operation;
use erp_sdk::settings::SettingsScope;

const SETTING: &str = "sale.salesperson_draft_invoices";
const FORM: (&str, &str, &str) = ("sale.order", "view_order_form", "form");

async fn allow_drafts(tx: &mut Transaction) {
    let env = tx.env().sudo(true);
    let read = read_values(&env, tx, SettingsScope::Global {}, vec![SETTING.to_owned()])
        .await
        .unwrap();
    let read = erp_sdk::serde_json::to_value(&read).unwrap();
    assert_eq!(read["values"][0]["value"], false, "off by default");
    let revision = read["revision"].as_str().unwrap().to_owned();
    let change = vec![(SETTING.to_owned(), Value::Bool(true))];
    write_values(&env, tx, SettingsScope::Global {}, revision, change)
        .await
        .unwrap();
}

/// The Create Invoice buttons on the order form of this user.
async fn invoice_buttons(tx: &mut Transaction, env: &Env) -> usize {
    accountant_form::compiled_nodes(tx, env, "sale", FORM)
        .await
        .iter()
        .filter(|node| node["name"] == "action_open_invoice_wizard")
        .count()
}

/// The drafts of the orders, read past the caller's rights: id, total (negative on a credit note),
/// salesperson.
async fn drafts(tx: &mut Transaction, orders: &[i64]) -> Vec<(i64, Decimal, Option<i64>)> {
    tx.flush().await.unwrap();
    tx.query(
        "SELECT DISTINCT m.id::int8,
                CASE m.move_type WHEN 'out_refund' THEN -m.amount_total ELSE m.amount_total END,
                m.invoice_user_id::int8
         FROM account_move m JOIN account_move_line l ON l.move_id=m.id
         JOIN sale_invoice_item k ON k.invoice_item_id=l.id
         JOIN sale_order_line s ON s.id=k.sale_line_id
         WHERE s.order_id=ANY($1) AND m.state='draft' ORDER BY 1",
        &[&orders],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| (row.get(0), row.get(1), row.get(2)))
    .collect()
}

/// Run the wizard for `order` as its user, in the companies its environment selects, with the
/// `ticked` options.
async fn bill(
    tx: &mut Transaction,
    order: &Records,
    method: &str,
    percentage: i64,
    ticked: &[&'static str],
) -> erp_sdk::Result<(Records, Value)> {
    let mut vals = RawVals::new()
        .set_cell("sale_order_id", Cell::Id(order.ids()[0]))
        .set_cell("advance_payment_method", text(method))
        .set_cell("amount", Cell::Decimal(percentage.into()));
    for option in ticked {
        vals = vals.set_cell(*option, Cell::Bool(true));
    }
    let wizards = order.env().records("sale.advance.payment.inv").unwrap();
    tx.savepoint(async |tx| {
        let wizard = wizards.create(tx, vec![vals]).await?;
        let result = wizard.call(tx, "action_create_invoices", ()).await?;
        Ok((wizard, result))
    })
    .await
}

/// Both steps of the wizard refuse this order with `message`.
async fn refused(tx: &mut Transaction, order: &Records, message: &str) {
    let opening = tx
        .savepoint(async |tx| {
            order
                .call::<_, Value>(tx, "action_open_invoice_wizard", ())
                .await
        })
        .await;
    let regular = bill(tx, order, "delivered", 0, &[]).await;
    let advance = bill(tx, order, "percentage", 30, &[]).await;
    for denied in [
        opening.unwrap_err(),
        regular.unwrap_err(),
        advance.unwrap_err(),
    ] {
        assert_eq!(denied.kind(), ErrorKind::Access, "{denied}");
        assert!(denied.to_string().contains(message), "{denied}");
    }
    assert!(drafts(tx, &order.ids()).await.is_empty());
}

#[test]
fn a_salesperson_drafts_no_invoice_while_the_setting_is_off() {
    run(async {
        let f = setup().await;
        let mut seed = f.installed.begin(SUPERUSER_ID).await.unwrap();
        let order = confirmed_sale(&mut seed, f.company, f.customer, f.seller, f.desk).await;
        seed.commit().await.unwrap();
        drop(seed);
        let orm = policy_orm(&f.db, &f.installed).await;
        let mut tx = orm.begin(UserId::new(f.seller).unwrap()).await.unwrap();
        let env = env_of(&tx, f.company);
        assert_eq!(invoice_buttons(&mut tx, &env).await, 0);
        let order = order.with_env(env);
        refused(
            &mut tx,
            &order,
            "An Accounting User is required to invoice a sales order.",
        )
        .await;
        tx.rollback().await.unwrap();
        drop(tx);
        f.db.cleanup().await.unwrap();
    });
}

#[test]
fn a_salesperson_drafts_the_invoices_of_own_orders_and_accounting_posts_them() {
    run(async {
        let f = setup().await;
        let mut seed = erp_testkit::begin_audited_fixture(&f.installed, SUPERUSER_ID)
            .await
            .unwrap();
        allow_drafts(&mut seed).await;
        let mut groups = Vec::new();
        for (module, group) in [
            ("base", "group_user"),
            ("sales_team", "group_sale_salesman"),
            ("account", "group_account_user"),
        ] {
            groups.push(xmlid(&mut seed, module, group).await);
        }
        let both = user(&mut seed, f.company, "invoice-both", &groups).await;
        let order = confirmed_sale(&mut seed, f.company, f.customer, f.seller, f.desk).await;
        // billed on delivery, which the salesperson enters on the order
        env_of(&seed, f.company)
            .records("product.product")
            .unwrap()
            .browse([f.service])
            .unwrap()
            .write(
                &mut seed,
                RawVals::new().set_cell("invoice_policy", text("delivery")),
            )
            .await
            .unwrap();
        let returned = confirmed_sale(&mut seed, f.company, f.customer, f.seller, f.service).await;
        seed.commit().await.unwrap();
        drop(seed);
        let orm = policy_orm(&f.db, &f.installed).await;

        for login in [f.seller, both] {
            let mut tx = orm.begin(UserId::new(login).unwrap()).await.unwrap();
            let env = env_of(&tx, f.company);
            assert_eq!(invoice_buttons(&mut tx, &env).await, 1);
            tx.rollback().await.unwrap();
        }

        let mut tx = orm.begin(UserId::new(f.seller).unwrap()).await.unwrap();
        let order = order.with_env(env_of(&tx, f.company));
        let _: Value = order
            .call(&mut tx, "action_open_invoice_wizard", ())
            .await
            .unwrap();
        let (wizard, result) = bill(&mut tx, &order, "percentage", 30, &[]).await.unwrap();
        let Value::Json(notice) = result else {
            panic!("expected a notification");
        };
        assert_eq!(notice["tag"], "display_notification");
        assert_eq!(
            notice["params"]["next"]["type"],
            "ir.actions.act_window_close"
        );
        let found = drafts(&mut tx, &order.ids()).await;
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].1, found[0].2), (60.into(), Some(f.seller)));
        let again: erp_sdk::Result<Value> = tx
            .savepoint(async |tx| wizard.call(tx, "action_create_invoices", ()).await)
            .await;
        assert!(again.is_err());
        assert_eq!(drafts(&mut tx, &order.ids()).await, found);

        // the regular invoice deducts the advance
        let (_, result) = bill(&mut tx, &order, "delivered", 0, &[]).await.unwrap();
        assert!(matches!(result, Value::Json(json) if json["tag"] == "display_notification"));
        let found = drafts(&mut tx, &order.ids()).await;
        assert_eq!(
            found.iter().map(|draft| draft.1).collect::<Vec<_>>(),
            [60.into(), 140.into()]
        );

        // after a return the regular invoice is the draft credit note of the returned quantity
        let returned = returned.with_env(env_of(&tx, f.company));
        let line = returned.related(&mut tx, "order_line").await.unwrap();
        for delivered in [2, 1] {
            line.write(
                &mut tx,
                RawVals::new().set_cell("qty_delivered", Cell::Decimal(delivered.into())),
            )
            .await
            .unwrap();
            bill(&mut tx, &returned, "delivered", 0, &[]).await.unwrap();
        }
        let credited = drafts(&mut tx, &returned.ids()).await;
        assert_eq!(
            credited.iter().map(|draft| draft.1).collect::<Vec<_>>(),
            [200.into(), (-100).into()]
        );

        // neither the invoices nor the direct method open up with the wizard
        let invoices = env_of(&tx, f.company)
            .records("account.move")
            .unwrap()
            .browse(found.iter().map(|draft| draft.0))
            .unwrap();
        for operation in [Operation::Read, Operation::Write] {
            let denied = invoices.check_access(&mut tx, operation).await.unwrap_err();
            assert_eq!(denied.kind(), ErrorKind::Access, "{denied}");
        }
        let post = invoices.browse([found[0].0]).unwrap();
        let posting = tx
            .savepoint(async |tx| post.call::<_, ()>(tx, "action_post", ()).await)
            .await;
        let direct = tx
            .savepoint(async |tx| {
                order
                    .call::<_, Value>(tx, "action_create_draft_invoice", ())
                    .await
            })
            .await;
        for denied in [posting.unwrap_err(), direct.unwrap_err()] {
            assert_eq!(denied.kind(), ErrorKind::Access, "{denied}");
        }
        // the order still opens for the salesperson
        for node in accountant_form::compiled_nodes(&mut tx, order.env(), "sale", FORM).await {
            if node["kind"] == "field" && node["field"]["model"] == "sale.order" {
                let field = node["field"]["name"].as_str().unwrap();
                order.cell(&mut tx, field).await.unwrap();
            }
        }
        tx.commit().await.unwrap();

        let mut tx = orm.begin(UserId::new(f.clerk).unwrap()).await.unwrap();
        let env = env_of(&tx, f.company);
        for draft in &found {
            let invoice = env
                .records("account.move")
                .unwrap()
                .browse([draft.0])
                .unwrap();
            invoice
                .call::<_, ()>(&mut tx, "action_post", ())
                .await
                .unwrap();
        }
        tx.rollback().await.unwrap();
        drop(tx);
        f.db.cleanup().await.unwrap();
    });
}

#[test]
fn a_salesperson_leaves_the_order_limit_and_the_deduction_to_accounting() {
    run(async {
        let f = setup().await;
        let mut seed = erp_testkit::begin_audited_fixture(&f.installed, SUPERUSER_ID)
            .await
            .unwrap();
        allow_drafts(&mut seed).await;
        let order = confirmed_sale(&mut seed, f.company, f.customer, f.seller, f.desk).await;
        seed.commit().await.unwrap();
        drop(seed);
        let orm = policy_orm(&f.db, &f.installed).await;
        let form = (
            "sale.advance.payment.inv",
            "view_sale_advance_payment_inv_form",
            "form",
        );
        let options = ["confirm_excess", "override_deduction", "deduction"];
        for (login, shown) in [(f.seller, 0), (f.clerk, options.len())] {
            let mut tx = orm.begin(UserId::new(login).unwrap()).await.unwrap();
            let order = order.with_env(env_of(&tx, f.company));
            let nodes = accountant_form::compiled_nodes(&mut tx, order.env(), "sale", form).await;
            let found = nodes
                .iter()
                .filter_map(|node| node["field"]["name"].as_str())
                .filter(|name| options.contains(name));
            assert_eq!(found.count(), shown);
            for (method, option) in [
                ("percentage", "confirm_excess"),
                ("delivered", "override_deduction"),
            ] {
                let result = bill(&mut tx, &order, method, 30, &[option]).await;
                if login == f.clerk {
                    result.unwrap();
                    continue;
                }
                let denied = result.unwrap_err();
                assert_eq!(denied.kind(), ErrorKind::Access, "{denied}");
                let message = "Only an Accounting User can allow";
                assert!(denied.to_string().contains(message), "{denied}");
                assert!(drafts(&mut tx, &order.ids()).await.is_empty());
            }
            tx.rollback().await.unwrap();
        }
        f.db.cleanup().await.unwrap();
    });
}

#[test]
fn a_salesperson_drafts_nothing_for_an_order_of_a_colleague_or_an_unselected_company() {
    run(async {
        let f = setup().await;
        let mut seed = erp_testkit::begin_audited_fixture(&f.installed, SUPERUSER_ID)
            .await
            .unwrap();
        allow_drafts(&mut seed).await;
        let env = env_of(&seed, f.company);
        let company = env
            .records("res.company")
            .unwrap()
            .browse([f.company])
            .unwrap();
        let currency = company.cell(&mut seed, "currency_id").await.unwrap();
        let other = create(
            &mut seed,
            f.company,
            "res.company",
            RawVals::new()
                .set_cell("name", text("Second sales company"))
                .set_cell("currency_id", currency),
        )
        .await;
        env.records("res.users")
            .unwrap()
            .browse([f.seller])
            .unwrap()
            .write(
                &mut seed,
                RawVals::new()
                    .set_commands("company_ids", [Command::set([id(f.company), id(other)])]),
            )
            .await
            .unwrap();
        let colleague = confirmed_sale(&mut seed, f.company, f.customer, f.clerk, f.desk).await;
        let elsewhere = confirmed_sale(&mut seed, other, f.customer, f.seller, f.desk).await;
        seed.commit().await.unwrap();
        drop(seed);
        let orm = policy_orm(&f.db, &f.installed).await;
        let mut tx = orm.begin(UserId::new(f.seller).unwrap()).await.unwrap();
        let selected = tx
            .env()
            .with_context([("allowed_company_ids", Value::list([Value::Int(f.company)]))]);
        refused(&mut tx, &colleague.with_env(selected.clone()), "").await;
        let order = elsewhere.with_env(selected.clone());
        let opening = tx
            .savepoint(async |tx| {
                order
                    .call::<_, Value>(tx, "action_open_invoice_wizard", ())
                    .await
            })
            .await;
        assert_eq!(opening.unwrap_err().kind(), ErrorKind::Access);
        let request = RawVals::new().set_cell("sale_order_id", Cell::Id(order.ids()[0]));
        let wizards = selected.records("sale.advance.payment.inv").unwrap();
        let request = tx
            .savepoint(async |tx| wizards.create(tx, vec![request]).await)
            .await;
        assert_eq!(request.unwrap_err().kind(), ErrorKind::Access);
        // the same order is billable once its company is selected
        let companies = [other, f.company].map(Value::Int);
        let selected = tx
            .env()
            .with_context([("allowed_company_ids", Value::list(companies))]);
        let order = elsewhere.with_env(selected.clone());
        let _: Value = order
            .call(&mut tx, "action_open_invoice_wizard", ())
            .await
            .unwrap();

        // a request names only an order that its author may read, from the start and later
        let wizards = selected.records("sale.advance.payment.inv").unwrap();
        let naming =
            |order: &Records| RawVals::new().set_cell("sale_order_id", Cell::Id(order.ids()[0]));
        let own = wizards.create(&mut tx, vec![naming(&order)]).await.unwrap();
        let created = tx
            .savepoint(async |tx| wizards.create(tx, vec![naming(&colleague)]).await)
            .await;
        let changed = tx
            .savepoint(async |tx| own.write(tx, naming(&colleague)).await)
            .await;
        for denied in [created.map(drop), changed] {
            assert_eq!(denied.unwrap_err().kind(), ErrorKind::Access);
        }
        tx.rollback().await.unwrap();
        drop(tx);
        f.db.cleanup().await.unwrap();
    });
}

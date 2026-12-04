// SPDX-License-Identifier: MIT OR Apache-2.0
//! Additional goods must go through an RFQ with its own approval and receiving workflow.
use super::{create, installed, run};
use erp_sdk::prelude::*;
use erp_sdk::{Context, ErrorKind, SUPERUSER_ID};

#[test]
fn adding_goods_to_a_confirmed_order_never_leaves_unreceivable_demand() {
    run(async {
        let (db, orm, buyer) = installed().await;
        let mut setup = orm.begin(SUPERUSER_ID).await.unwrap();
        let company: i64 = setup
            .query(
                "SELECT res_id FROM ir_model_data WHERE module='base' AND name='main_company'",
                &[],
            )
            .await
            .unwrap()[0]
            .get(0);
        let unit: i64 = setup
            .query(
                "SELECT res_id FROM ir_model_data WHERE module='uom' AND name='product_uom_unit'",
                &[],
            )
            .await
            .unwrap()[0]
            .get(0);
        let env = setup.env().with_company(company).unwrap();
        let vendor = create(
            &mut setup,
            &env,
            "res.partner",
            RawVals::new().set_cell("name", Cell::Str("Receipt supplier".into())),
        )
        .await;
        let sku = |name: &str, kind: &str| {
            RawVals::new()
                .set_cell("name", Cell::Str(name.into()))
                .set_cell("type", Cell::Str(kind.into()))
                .set_cell("is_storable", Cell::Bool(kind == "consu"))
                .set_cell("uom_id", Cell::Id(unit))
        };
        let original = create(&mut setup, &env, "product.product", sku("Bolt", "consu")).await;
        let extra = create(&mut setup, &env, "product.product", sku("Nut", "consu")).await;
        let service = create(
            &mut setup,
            &env,
            "product.product",
            sku("Handling", "service"),
        )
        .await;
        setup.commit().await.unwrap();
        drop(setup);

        let mut tx = orm
            .begin_with(buyer, Context::new().with_company_id(company))
            .await
            .unwrap();
        let env = tx.env();
        let lines = env.records("purchase.order.line").unwrap();
        let line = |product: &Records, qty: i64| {
            RawVals::new()
                .set_cell("product_id", Cell::Id(product.ids()[0]))
                .set_cell("price_unit", Cell::Decimal(1.into()))
                .set_cell("product_qty", Cell::Decimal(qty.into()))
        };
        let header = || RawVals::new().set_cell("partner_id", Cell::Id(vendor.ids()[0]));
        let po = create(
            &mut tx,
            &env,
            "purchase.order",
            header().set_commands("order_line", [Command::Create(line(&original, 2))]),
        )
        .await;
        let _: () = po.call(&mut tx, "button_confirm", ()).await.unwrap();
        let order_id = Cell::Id(po.ids()[0]);
        let picking = po.related(&mut tx, "direct_receipt_id").await.unwrap();
        let movement = picking.related(&mut tx, "move_ids").await.unwrap();
        assert_eq!(movement.len(), 1);

        // Receipt-free additions still work. A mixed batch that includes goods must not
        // retain either line or leave either amount in the order total.
        lines
            .create(
                &mut tx,
                vec![
                    line(&service, 1).set_cell("order_id", order_id.clone()),
                    RawVals::new()
                        .set_cell("order_id", order_id.clone())
                        .set_cell("display_type", Cell::Str("line_note".into()))
                        .set_cell("name", Cell::Str("Delivery note".into())),
                ],
            )
            .await
            .unwrap();
        let original_lines = po.related(&mut tx, "order_line").await.unwrap().ids();
        assert_eq!(original_lines.len(), 3);
        for state in ["assigned", "done"] {
            if state == "done" {
                let _: () = picking.call(&mut tx, "button_validate", ()).await.unwrap();
            }
            assert_eq!(
                picking.cell(&mut tx, "state").await.unwrap(),
                Cell::Str(state.into())
            );
            for _ in 0..2 {
                let result = tx
                    .savepoint(async |tx| {
                        lines
                            .create(
                                tx,
                                vec![
                                    line(&service, 1).set_cell("order_id", order_id.clone()),
                                    line(&extra, 3).set_cell("order_id", order_id.clone()),
                                ],
                            )
                            .await
                    })
                    .await;
                let error = result.unwrap_err();
                assert_eq!(error.kind(), ErrorKind::UserError, "{error}");
                assert!(
                    error.message().contains("new request for quotation"),
                    "{error}"
                );
            }
            assert_eq!(
                po.related(&mut tx, "order_line").await.unwrap().ids(),
                original_lines
            );
            assert_eq!(
                po.cell(&mut tx, "amount_total").await.unwrap(),
                Cell::Decimal(3.into())
            );
            assert_eq!(
                po.cell(&mut tx, "receipt_count").await.unwrap(),
                Cell::Int(1)
            );
            assert_eq!(
                picking.related(&mut tx, "move_ids").await.unwrap().ids(),
                movement.ids()
            );
            assert_eq!(
                movement.cell(&mut tx, "state").await.unwrap(),
                Cell::Str(state.into())
            );
            assert_eq!(
                movement.cell(&mut tx, "product_id").await.unwrap(),
                Cell::Id(original.ids()[0])
            );
            assert_eq!(
                movement.cell(&mut tx, "product_uom_qty").await.unwrap(),
                Cell::Decimal(2.into())
            );
        }
        assert_eq!(
            movement.cell(&mut tx, "quantity").await.unwrap(),
            Cell::Decimal(2.into())
        );

        // A service-only PO has no receipt link; that is not a reason to allow its first
        // physical line after confirmation. The same goods on a new RFQ do get a receipt.
        let services = create(
            &mut tx,
            &env,
            "purchase.order",
            header().set_commands("order_line", [Command::Create(line(&service, 1))]),
        )
        .await;
        let _: () = services.call(&mut tx, "button_confirm", ()).await.unwrap();
        assert_eq!(
            services.cell(&mut tx, "receipt_count").await.unwrap(),
            Cell::Int(0)
        );
        let error = tx
            .savepoint(async |tx| {
                services
                    .write(
                        tx,
                        RawVals::new()
                            .set_commands("order_line", [Command::Create(line(&extra, 3))]),
                    )
                    .await
            })
            .await
            .unwrap_err();
        assert!(
            error.message().contains("new request for quotation"),
            "{error}"
        );
        let new_order = create(
            &mut tx,
            &env,
            "purchase.order",
            header().set_commands("order_line", [Command::Create(line(&extra, 3))]),
        )
        .await;
        let _: () = new_order.call(&mut tx, "button_confirm", ()).await.unwrap();
        assert_eq!(
            new_order.cell(&mut tx, "receipt_count").await.unwrap(),
            Cell::Int(1)
        );
        tx.rollback().await.unwrap();
        drop(tx);
        drop(orm);
        db.cleanup().await.unwrap();
    });
}

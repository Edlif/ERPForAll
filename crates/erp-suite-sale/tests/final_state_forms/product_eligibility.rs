// SPDX-License-Identifier: MIT OR Apache-2.0
//! Commercial line pickers and historical product references use different operations.
use super::{create, installed, run};
use erp_sdk::expr::{EvalContext, ExprValue, eval_ast, wire::ValidatedAst};
use erp_sdk::prelude::*;

#[test]
fn order_line_pickers_use_the_eligibility_for_their_operation() {
    run(async {
        let (_db, orm, reader) = installed().await;
        let mut tx = orm.begin(reader).await.unwrap();
        for (model, flag) in [
            ("sale.order.line", "sale_ok"),
            ("purchase.order.line", "purchase_ok"),
        ] {
            let requests =
                ["list", "form"].map(|kind| Value::list([Value::False, Value::str(kind)]));
            let views = erp_addon_web::metadata_test_support::test_get_views(
                &tx.env(),
                &mut tx,
                model,
                requests.to_vec(),
                32 * 1024 * 1024,
            )
            .await
            .unwrap();
            let description = serde_json::to_value(views).unwrap();
            let views = description["views"].as_array().unwrap();
            assert_eq!(views.len(), 2);
            for view in views {
                let assert_picker = |field: &str, criterion: &str, value: ExprValue| {
                    let picker = view["nodes"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|node| {
                            node["field"]["name"] == field && node["field"]["model"] == model
                        })
                        .unwrap_or_else(|| panic!("missing picker {model}.{field}"));
                    let bytes = serde_json::to_vec(&picker["options"]["domain"]).unwrap();
                    let ast =
                        ValidatedAst::from_json(&bytes).expect("the picker has a compiled domain");
                    assert_eq!(
                        eval_ast(ast.as_expr(), &EvalContext::standard()).unwrap(),
                        ExprValue::list(vec![ExprValue::tuple(vec![
                            criterion.into(),
                            "=".into(),
                            value
                        ])]),
                        "{model}.{field} must offer only eligible records"
                    );
                };
                assert_picker("product_id", flag, true.into());
                if model == "purchase.order.line" {
                    assert_picker("tax_ids", "type_tax_use", "purchase".into());
                }
            }
        }
    });
}

#[test]
fn disabling_a_catalog_product_keeps_existing_sales_and_purchase_lines_readable() {
    run(async {
        let (_db, orm, reader) = installed().await;
        let mut tx = orm.begin(reader).await.unwrap();
        let company: i64 = tx.query("SELECT res_id::int8 FROM ir_model_data WHERE module='base' AND name='main_company'", &[]).await.unwrap()[0].get(0);
        let env = tx.env().with_company(company).unwrap();
        let partner = create(
            &mut tx,
            &env,
            "res.partner",
            RawVals::new().set_cell("name", Cell::Str("Catalog partner".into())),
        )
        .await;
        let template = create(
            &mut tx,
            &env,
            "product.template",
            RawVals::new()
                .set_cell("name", Cell::Str("Catalog service".into()))
                .set_cell("type", Cell::Str("service".into())),
        )
        .await;
        let variant = env
            .records("product.product")
            .unwrap()
            .search(
                &mut tx,
                &Domain::field("product_tmpl_id")
                    .unwrap()
                    .eq(template.ids()[0]),
            )
            .await
            .unwrap();
        let id = variant.ids()[0];
        let mut saved_lines = Vec::new();
        for (header, line) in [
            ("sale.order", "sale.order.line"),
            ("purchase.order", "purchase.order.line"),
        ] {
            let order = create(
                &mut tx,
                &env,
                header,
                RawVals::new()
                    .set_cell("partner_id", Cell::Id(partner.ids()[0]))
                    .set_cell("company_id", Cell::Id(company)),
            )
            .await;
            let created = create(
                &mut tx,
                &env,
                line,
                RawVals::new()
                    .set_cell("order_id", Cell::Id(order.ids()[0]))
                    .set_cell("product_id", Cell::Id(id)),
            )
            .await;
            saved_lines.push((line, created.ids()[0]));
        }
        template
            .write(
                &mut tx,
                RawVals::new()
                    .set_cell("sale_ok", Cell::Bool(false))
                    .set_cell("purchase_ok", Cell::Bool(false)),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let mut read = orm.begin(reader).await.unwrap();
        for (model, line_id) in saved_lines {
            let line = read
                .env()
                .with_company(company)
                .unwrap()
                .records(model)
                .unwrap()
                .browse([line_id])
                .unwrap();
            assert_eq!(
                line.cell(&mut read, "product_id").await.unwrap(),
                Cell::Id(id)
            );
        }
    });
}

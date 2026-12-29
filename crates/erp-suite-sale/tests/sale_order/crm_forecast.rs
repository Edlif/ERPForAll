// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use erp_addon_reporting::runtime;
use erp_fields::{Date, Decimal};
use erp_orm::Env;
use serde_json::{Value as Json, json};

async fn forecast(
    env: &Env,
    tx: &mut Transaction,
    company: i64,
    month: Date,
    metric: &str,
    measure: &str,
) -> Decimal {
    let id = xmlid(tx, "crm", "forecast_report").await;
    let (y, m, _) = month.ymd();
    let following = if m == 12 {
        Date::from_ymd(y + 1, 1, 1)
    } else {
        Date::from_ymd(y, m + 1, 1)
    }
    .unwrap();
    let end = Date::from_days(following.days() - 1);
    let options = runtime::report_options(
        env,
        tx,
        id,
        &json!({
            "report":id, "companies":[company],
            "date":{"preset":"custom","from":month.to_string(),"to":end.to_string()}
        }),
    )
    .await
    .unwrap()["options"]
        .clone();
    let column = options["columns"]
        .as_array()
        .unwrap()
        .iter()
        .position(|c| c["label"] == measure)
        .unwrap();
    let report = runtime::report_lines(env, tx, &options).await.unwrap();
    let row = report["lines"]
        .as_array()
        .unwrap()
        .iter()
        .find(|line| line["name"] == metric)
        .unwrap();
    let cell = row["cells"].as_array().unwrap().get(column).unwrap();
    match cell.get("value").expect("every report cell has a value") {
        Json::String(n) => n.parse().unwrap(),
        Json::Null => Decimal::ZERO,
        value => panic!("invalid numeric report value {value}"),
    }
}

#[test]
fn monthly_forecast_separates_close_dates_quota_and_frozen_fx() {
    run(async {
        let (_db, system, _) = cloned_sale_system().await;
        let installed = Box::pin(system.button_immediate_install(
            &system.system_env(Context::new()),
            &[ModuleName::new("crm").unwrap()],
        ))
        .await
        .unwrap();
        let mut tx = erp_testkit::begin_audited_fixture(&installed.orm, SUPERUSER_ID)
            .await
            .unwrap();
        let world = world(&mut tx).await;
        admin(&mut tx).await;
        let seller = user(&mut tx, "forecast-owner", "group_sale_salesman").await;
        let team = team(&mut tx, "Forecast team", seller).await;
        let env = tx.env().with_company(world.company).unwrap();
        let today = env.context_today().unwrap();
        let (y, m, _) = today.ymd();
        let month = Date::from_ymd(y, m, 1).unwrap();
        let next = if m == 12 {
            Date::from_ymd(y + 1, 1, 1)
        } else {
            Date::from_ymd(y, m + 1, 1)
        }
        .unwrap();
        let yesterday = Date::from_days(today.days() - 1);
        let (home, foreign) = prices::foreign_rates(&mut tx, &world, yesterday, "0.01").await;
        let quotas = env.records("crm.quota").unwrap();
        let periods = [month, next]
            .map(|start| {
                RawVals::new()
                    .set_cell("user_id", Cell::Id(seller))
                    .set_cell("team_id", Cell::Id(team))
                    .set_cell("company_id", Cell::Id(world.company))
                    .set_cell("month", Cell::Date(start))
                    .set_cell("amount", Cell::Decimal(1_500.into()))
            })
            .to_vec();
        let quota_rows = quotas.create(&mut tx, periods).await.unwrap();
        let current_quota = quota_rows.iter().next().unwrap();
        assert_eq!(
            current_quota
                .cell(&mut tx, "achieved_amount")
                .await
                .unwrap(),
            Cell::Decimal(Decimal::ZERO)
        );
        let lead = env
            .records("crm.lead")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("kind", Cell::Str("opportunity".into()))
                        .set_cell("name", Cell::Str("Export deal".into()))
                        .set_cell("user_id", Cell::Id(seller))
                        .set_cell("team_id", Cell::Id(team))
                        .set_cell("partner_id", Cell::Id(world.customer))
                        .set_cell("date_deadline", Cell::Date(next))
                        .set_cell("deal_currency_id", Cell::Id(foreign))
                        .set_cell("deal_amount", Cell::Decimal(prices::dec("9.995"))),
                ],
            )
            .await
            .unwrap();
        // Quantize the original currency before applying the 100:1 rate. This keeps
        // the open forecast and the eventual Won amount based on the same principal.
        assert_eq!(
            lead.cell(&mut tx, "deal_amount").await.unwrap(),
            Cell::Decimal(10.into())
        );
        assert_eq!(
            lead.cell(&mut tx, "expected_revenue").await.unwrap(),
            Cell::Decimal(1_000.into())
        );
        assert_eq!(
            forecast(
                &env,
                &mut tx,
                world.company,
                next,
                "Open Forecast",
                "weighted"
            )
            .await,
            Decimal::from(100)
        );
        let _: () = lead
            .call(&mut tx, "action_win", ("Signed contract".to_string(),))
            .await
            .unwrap();
        assert_eq!(
            lead.cell(&mut tx, "closed_date").await.unwrap(),
            Cell::Date(today)
        );
        assert_eq!(
            lead.cell(&mut tx, "won_currency_id").await.unwrap(),
            Cell::Id(home)
        );
        assert_eq!(
            lead.cell(&mut tx, "won_amount").await.unwrap(),
            Cell::Decimal(1_000.into())
        );
        env.records("res.currency.rate")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Date(today))
                        .set_cell("rate", Cell::Decimal(2.into()))
                        .set_cell("company_id", Cell::Id(world.company))
                        .set_cell("currency_id", Cell::Id(foreign)),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            lead.cell(&mut tx, "won_amount").await.unwrap(),
            Cell::Decimal(1_000.into())
        );
        assert_eq!(
            forecast(
                &env,
                &mut tx,
                world.company,
                next,
                "Remaining to Target",
                "amount"
            )
            .await,
            Decimal::from(1_500)
        );
        assert_eq!(
            forecast(&env, &mut tx, world.company, next, "Closed Won", "amount").await,
            Decimal::ZERO
        );
        assert_eq!(
            forecast(&env, &mut tx, world.company, month, "Closed Won", "amount").await,
            Decimal::from(1_000)
        );
        assert_eq!(
            forecast(
                &env,
                &mut tx,
                world.company,
                month,
                "Remaining to Target",
                "amount"
            )
            .await,
            Decimal::from(500)
        );
        assert_eq!(
            current_quota
                .cell(&mut tx, "remaining_amount")
                .await
                .unwrap(),
            Cell::Decimal(500.into())
        );
        let action: Value = current_quota
            .call(&mut tx, "action_view_credited_deals", ())
            .await
            .unwrap();
        let Value::Json(action) = action else {
            panic!("expected a window action")
        };
        let credited = erp_sdk::Domain::from_json(&action["domain"]).unwrap();
        assert_eq!(
            env.records("crm.lead")
                .unwrap()
                .search(&mut tx, &credited)
                .await
                .unwrap()
                .ids(),
            lead.ids()
        );
        // The winning period follows the date of the decision even when the expected close was next month.
        let _: () = lead.call(&mut tx, "action_reopen", ()).await.unwrap();
        assert_eq!(
            current_quota
                .cell(&mut tx, "remaining_amount")
                .await
                .unwrap(),
            Cell::Decimal(1_500.into())
        );
        assert_eq!(
            forecast(&env, &mut tx, world.company, month, "Closed Won", "amount").await,
            Decimal::ZERO
        );
        assert_eq!(
            forecast(
                &env,
                &mut tx,
                world.company,
                next,
                "Open Forecast",
                "amount"
            )
            .await,
            Decimal::from(1_000)
        );
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_sales_manager_corrects_who_gets_the_credit_in_the_month_of_the_win() {
    run(async {
        let (db, installed) = crm_lifecycle::install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let world = world(&mut setup).await;
        admin(&mut setup).await;
        let manager = user(&mut setup, "credit.manager", "group_sale_manager").await;
        let first = user(&mut setup, "credit.first", "group_sale_salesman").await;
        let second = user(&mut setup, "credit.second", "group_sale_salesman").await;
        let north = team(&mut setup, "Credit north", first).await;
        let south = team(&mut setup, "Credit south", second).await;
        let env = setup.env().with_company(world.company).unwrap();
        // The new team works in its own pipeline; the closed deal keeps the one it was won in.
        let pipeline = env
            .records("crm.pipeline")
            .unwrap()
            .create(
                &mut setup,
                vec![RawVals::new().set_cell("name", Cell::Str("South only".into()))],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        env.records("crm.stage")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Visit".into()))
                        .set_cell("pipeline_id", Cell::Id(pipeline)),
                ],
            )
            .await
            .unwrap();
        env.records("crm.team")
            .unwrap()
            .browse([south])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_cell("crm_pipeline_id", Cell::Id(pipeline)),
            )
            .await
            .unwrap();
        let (year, month, _) = env.context_today().unwrap().ymd();
        let this_month = Date::from_ymd(year, month, 1).unwrap();
        let decided = Date::from_days(this_month.days() - 5);
        let (year, month, _) = decided.ymd();
        let last_month = Date::from_ymd(year, month, 1).unwrap();
        let quotas = env
            .records("crm.quota")
            .unwrap()
            .create(
                &mut setup,
                [(first, north), (second, south)]
                    .map(|(seller, team)| {
                        RawVals::new()
                            .set_cell("user_id", Cell::Id(seller))
                            .set_cell("team_id", Cell::Id(team))
                            .set_cell("company_id", Cell::Id(world.company))
                            .set_cell("month", Cell::Date(last_month))
                            .set_cell("amount", Cell::Decimal(500.into()))
                    })
                    .to_vec(),
            )
            .await
            .unwrap()
            .ids();
        let lead = env
            .records("crm.lead")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("kind", Cell::Str("opportunity".into()))
                        .set_cell("name", Cell::Str("Credited deal".into()))
                        .set_cell("user_id", Cell::Id(first))
                        .set_cell("team_id", Cell::Id(north))
                        .set_cell("partner_id", Cell::Id(world.customer))
                        .set_cell("deal_amount", Cell::Decimal(500.into())),
                ],
            )
            .await
            .unwrap();
        let _: () = lead
            .call(&mut setup, "action_win", ("Signed".to_string(),))
            .await
            .unwrap();
        let lead = lead.int().unwrap();
        setup.flush().await.unwrap();
        setup
            .execute(
                "UPDATE crm_lead SET closed_date = $1 WHERE id = $2",
                &[&decided, &lead],
            )
            .await
            .unwrap();
        let member = membership(&mut setup, second).await;
        setup.commit().await.unwrap();
        drop(setup);

        let policy = policy_orm(&db, &installed).await;
        let context = Context::new().with_company_id(world.company);
        let correction = RawVals::new()
            .set_cell("team_id", Cell::Id(south))
            .set_cell("salesperson_member_id", Cell::Id(member))
            .set_cell("user_id", Cell::Id(second));
        let mut tx = policy
            .begin_with(erp_orm::UserId::new(first).unwrap(), context.clone())
            .await
            .unwrap();
        let own = tx
            .env()
            .records("crm.lead")
            .unwrap()
            .browse([lead])
            .unwrap();
        refused(
            write(&mut tx, &own, correction.clone()).await,
            ErrorKind::UserError,
            "Ask a sales manager to correct the sales team or salesperson",
        );
        tx.rollback().await.unwrap();
        drop(tx);

        let mut tx = policy
            .begin_with(erp_orm::UserId::new(manager).unwrap(), context)
            .await
            .unwrap();
        let deal = tx
            .env()
            .records("crm.lead")
            .unwrap()
            .browse([lead])
            .unwrap();
        let quotas = tx
            .env()
            .records("crm.quota")
            .unwrap()
            .browse(quotas)
            .unwrap();
        let money = |amount: i64| Cell::Decimal(Decimal::from(amount));
        assert_eq!(
            quotas.cells(&mut tx, "achieved_amount").await.unwrap(),
            [money(500), money(0)]
        );
        refused(
            write(
                &mut tx,
                &deal,
                correction
                    .clone()
                    .set_cell("deal_amount", Cell::Decimal(900.into())),
            )
            .await,
            ErrorKind::UserError,
            "Reopen the opportunity",
        );
        // Choosing the other team on the form must not propose its pipeline for a closed deal.
        let map = |entries: Vec<(&str, Value)>| {
            Value::Map(std::sync::Arc::new(
                entries
                    .into_iter()
                    .map(|(key, value)| (key.to_owned(), value))
                    .collect::<erp_sdk::ValueMap>(),
            ))
        };
        let changed = deal
            .web_call(
                &mut tx,
                "onchange",
                &map(vec![
                    ("values", map(vec![("team_id", Value::Int(south))])),
                    ("field_names", Value::list([Value::str("team_id")])),
                    (
                        "fields_spec",
                        map(vec![
                            ("team_id", map(Vec::new())),
                            ("pipeline_id", map(Vec::new())),
                            ("stage_id", map(Vec::new())),
                        ]),
                    ),
                ]),
            )
            .await
            .unwrap();
        let proposed = changed.dict().unwrap().get("value").unwrap();
        assert!(proposed.dict().unwrap().get("pipeline_id").is_err());

        let mut kept = Vec::new();
        for field in ["closed_date", "won_amount", "won_rate", "pipeline_id"] {
            kept.push((field, deal.cell(&mut tx, field).await.unwrap()));
        }
        assert_eq!(kept[0].1, Cell::Date(decided));
        assert_eq!(kept[1].1, money(500));
        write(&mut tx, &deal, correction.clone()).await.unwrap();
        write(&mut tx, &deal, correction).await.unwrap();
        for (field, expected) in kept {
            assert_eq!(deal.cell(&mut tx, field).await.unwrap(), expected);
        }
        assert_eq!(text(&mut tx, &deal, "state").await, "won");
        for field in ["user_id", "won_user_id"] {
            assert_eq!(many2one(&mut tx, &deal, field).await, Some(second));
        }
        for field in ["team_id", "won_team_id"] {
            assert_eq!(many2one(&mut tx, &deal, field).await, Some(south));
        }
        assert_eq!(
            quotas.cells(&mut tx, "achieved_amount").await.unwrap(),
            [money(0), money(500)]
        );

        // The form empties the membership with the team; the credited salesperson stays.
        write(
            &mut tx,
            &deal,
            RawVals::new()
                .set_cell("team_id", Cell::Id(north))
                .set_cell("salesperson_member_id", Cell::Null),
        )
        .await
        .unwrap();
        assert_eq!(many2one(&mut tx, &deal, "won_team_id").await, Some(north));
        assert_eq!(many2one(&mut tx, &deal, "won_user_id").await, Some(second));
        refused(
            write(
                &mut tx,
                &deal,
                RawVals::new().set_cell("user_id", Cell::Null),
            )
            .await,
            ErrorKind::Validation,
            "Choose the salesperson",
        );
        tx.commit().await.unwrap();
    });
}

/// What a closed deal was decided on, and what the reports and quotas count.
async fn outcome(tx: &mut Transaction, deal: &Records) -> Vec<(&'static str, Cell)> {
    let mut cells = Vec::new();
    for field in [
        "state",
        "closed_date",
        "close_reason",
        "lost_reason_id",
        "won_amount",
        "won_rate",
        "won_count",
        "won_user_id",
        "won_team_id",
        "user_id",
        "team_id",
        "partner_id",
        "pipeline_id",
        "stage_id",
        "currency_id",
        "deal_currency_id",
        "deal_amount",
        "expected_revenue",
        "probability",
        "forecast_category",
        "date_deadline",
    ] {
        cells.push((field, deal.cell(tx, field).await.unwrap()));
    }
    cells
}

#[test]
fn a_closed_deal_accepts_follow_up_changes_and_keeps_its_outcome() {
    run(async {
        let (db, installed) = crm_lifecycle::install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let world = world(&mut setup).await;
        admin(&mut setup).await;
        let manager = user(&mut setup, "closed.manager", "group_sale_manager").await;
        let seller = user(&mut setup, "closed.seller", "group_sale_salesman").await;
        let colleague = user(&mut setup, "closed.colleague", "group_sale_salesman").await;
        let own = team(&mut setup, "Closed deals", seller).await;
        let other = team(&mut setup, "Other deals", colleague).await;
        let customer = partner(
            &mut setup,
            RawVals::new().set_cell("name", Cell::Str("Another customer".into())),
        )
        .await;
        let default_pipeline = xmlid(&mut setup, "crm", "pipeline_direct").await;
        let default_stage = xmlid(&mut setup, "crm", "stage_prospect").await;
        let currency: i64 = setup
            .query(
                "SELECT id::int8 FROM res_currency WHERE id <> \
                 (SELECT currency_id FROM res_company WHERE id = $1) ORDER BY id LIMIT 1",
                &[&world.company],
            )
            .await
            .unwrap()[0]
            .get(0);
        let env = setup.env().with_company(world.company).unwrap();
        let named = |name: &str| RawVals::new().set_cell("name", Cell::Str(name.into()));
        let tag = env
            .records("crm.tag")
            .unwrap()
            .create(&mut setup, vec![named("Reference customer")])
            .await
            .unwrap()
            .int()
            .unwrap();
        let pipeline = env
            .records("crm.pipeline")
            .unwrap()
            .create(&mut setup, vec![named("Discontinued")])
            .await
            .unwrap();
        let stage = env
            .records("crm.stage")
            .unwrap()
            .create(
                &mut setup,
                vec![named("Offer").set_cell("pipeline_id", Cell::Id(pipeline.int().unwrap()))],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        let today = env.context_today().unwrap();
        let decided = Date::from_days(today.days() - 40);
        let mut deals = Vec::new();
        for won in [true, false] {
            let deal = env
                .records("crm.lead")
                .unwrap()
                .create(
                    &mut setup,
                    vec![
                        named("Closed deal")
                            .set_cell("kind", Cell::Str("opportunity".into()))
                            .set_cell("user_id", Cell::Id(seller))
                            .set_cell("team_id", Cell::Id(own))
                            .set_cell("partner_id", Cell::Id(world.customer))
                            .set_cell("pipeline_id", Cell::Id(pipeline.int().unwrap()))
                            .set_cell("stage_id", Cell::Id(stage))
                            .set_cell("date_deadline", Cell::Date(decided))
                            .set_cell("deal_amount", Cell::Decimal(500.into())),
                    ],
                )
                .await
                .unwrap();
            refused(
                write(
                    &mut setup,
                    &deal,
                    RawVals::new().set_cell("forecast_category", Cell::Str("closed_won".into())),
                )
                .await,
                ErrorKind::Validation,
                "Use Win",
            );
            if won {
                let _: () = deal
                    .call(&mut setup, "action_win", ("Decided".to_owned(),))
                    .await
                    .unwrap();
            } else {
                crm_lifecycle::lose(&mut setup, &deal).await;
            }
            deals.push(deal.int().unwrap());
        }
        setup.flush().await.unwrap();
        setup
            .execute(
                "UPDATE crm_lead SET closed_date = $1 WHERE id = ANY($2)",
                &[&decided, &deals],
            )
            .await
            .unwrap();
        // The process of an old deal may be gone by the time somebody adds a note to it.
        pipeline
            .write(
                &mut setup,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        setup.commit().await.unwrap();
        drop(setup);

        let policy = policy_orm(&db, &installed).await;
        let context = Context::new().with_company_id(world.company);
        let mut tx = policy
            .begin_with(erp_orm::UserId::new(seller).unwrap(), context.clone())
            .await
            .unwrap();
        let leads = tx.env().records("crm.lead").unwrap();
        for deal in &deals {
            let deal = leads.browse([*deal]).unwrap();
            let kept = outcome(&mut tx, &deal).await;
            let category = deal.cell(&mut tx, "forecast_category").await.unwrap();
            let probability = deal.cell(&mut tx, "probability").await.unwrap();
            // The form and imports also send values that stay as they are.
            write(
                &mut tx,
                &deal,
                named("Closed deal, delivered")
                    .set_cell("forecast_category", category)
                    .set_cell("probability", probability)
                    .set_cell("next_step", Cell::Str("Ask for a reference".into()))
                    .set_cell("region", Cell::Str("West".into()))
                    .set_cell("description", Cell::Str("<p>Delivered in May</p>".into()))
                    .set_cell("user_id", Cell::Id(seller))
                    .set_cell("partner_id", Cell::Id(world.customer))
                    .set_cell("deal_amount", Cell::Decimal(500.into()))
                    .set_commands("tag_ids", [Command::link(id(tag))])
                    .set_commands(
                        "contact_role_ids",
                        [Command::create(
                            RawVals::new().set_cell("partner_id", Cell::Id(world.customer)),
                        )],
                    ),
            )
            .await
            .unwrap();
            assert_eq!(text(&mut tx, &deal, "name").await, "Closed deal, delivered");
            assert_eq!(
                text(&mut tx, &deal, "next_step").await,
                "Ask for a reference"
            );
            assert_eq!(text(&mut tx, &deal, "region").await, "West");
            assert_eq!(
                text(&mut tx, &deal, "description").await,
                "<p>Delivered in May</p>"
            );
            for field in ["tag_ids", "contact_role_ids"] {
                assert_eq!(deal.related(&mut tx, field).await.unwrap().len(), 1);
            }
            for (field, value) in [
                ("partner_id", Cell::Id(customer)),
                ("pipeline_id", Cell::Id(default_pipeline)),
                ("stage_id", Cell::Id(default_stage)),
                ("currency_id", Cell::Id(currency)),
                ("deal_currency_id", Cell::Id(currency)),
                ("deal_amount", Cell::Decimal(900.into())),
                ("expected_revenue", Cell::Decimal(900.into())),
                ("probability", Cell::Int(50)),
                ("forecast_category", Cell::Str("commit".into())),
                ("date_deadline", Cell::Date(today)),
                ("user_id", Cell::Id(colleague)),
                ("team_id", Cell::Id(other)),
            ] {
                // Reopening a win to correct its credit would move the closed date.
                let message = match (field, text(&mut tx, &deal, "state").await.as_str()) {
                    ("user_id" | "team_id", "won") => {
                        "Ask a sales manager to correct the sales team or salesperson"
                    }
                    ("user_id" | "team_id", _) => {
                        "Reopen the opportunity before changing its sales team"
                    }
                    _ => "pipeline, stage, amount, forecast or expected close.",
                };
                refused(
                    write(
                        &mut tx,
                        &deal,
                        RawVals::new()
                            .set_cell("next_step", Cell::Str("Not saved".into()))
                            .set_cell(field, value),
                    )
                    .await,
                    ErrorKind::UserError,
                    message,
                );
            }
            refused(
                write(
                    &mut tx,
                    &deal,
                    RawVals::new().set_cell("won_count", Cell::Int(7)),
                )
                .await,
                ErrorKind::Validation,
                "CRM maintains won_count",
            );
            assert_eq!(
                text(&mut tx, &deal, "next_step").await,
                "Ask for a reference"
            );
            assert_eq!(outcome(&mut tx, &deal).await, kept);
            assert!(kept.contains(&("closed_date", Cell::Date(decided))));
        }
        tx.commit().await.unwrap();
        drop(tx);

        // A sales manager corrects the credit of a win together with other details. A lost deal
        // has no credit to correct.
        let mut tx = policy
            .begin_with(erp_orm::UserId::new(manager).unwrap(), context)
            .await
            .unwrap();
        let leads = tx.env().records("crm.lead").unwrap();
        let [won, lost] = [deals[0], deals[1]].map(|deal| leads.browse([deal]).unwrap());
        let correction = RawVals::new()
            .set_cell("team_id", Cell::Id(other))
            .set_cell("salesperson_member_id", Cell::Null)
            .set_cell("next_step", Cell::Str("Hand over to delivery".into()));
        // A repeated save finds the credit already corrected and leaves the outcome alone.
        for _ in 0..2 {
            write(&mut tx, &won, correction.clone()).await.unwrap();
            assert_eq!(many2one(&mut tx, &won, "won_team_id").await, Some(other));
            assert_eq!(many2one(&mut tx, &won, "won_user_id").await, Some(seller));
            assert_eq!(
                text(&mut tx, &won, "next_step").await,
                "Hand over to delivery"
            );
            assert_eq!(
                won.cell(&mut tx, "closed_date").await.unwrap(),
                Cell::Date(decided)
            );
        }
        refused(
            write(&mut tx, &lost, correction).await,
            ErrorKind::UserError,
            "Reopen the opportunity before changing its sales team",
        );
        let both = leads.browse(deals).unwrap();
        let next_step = Cell::Str("Plan the yearly review".into());
        write(
            &mut tx,
            &both,
            RawVals::new().set_cell("next_step", next_step.clone()),
        )
        .await
        .unwrap();
        assert_eq!(
            both.cells(&mut tx, "next_step").await.unwrap(),
            [next_step.clone(), next_step]
        );
        tx.commit().await.unwrap();
    });
}

/// The form locks what the server refuses, so nobody loses an edit at Save.
#[test]
fn the_opportunity_form_locks_only_what_the_decision_fixed() {
    use erp_sdk::expr::ExprValue;
    run(async {
        let (db, installed) = crm_lifecycle::install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let world = world(&mut setup).await;
        admin(&mut setup).await;
        let manager = user(&mut setup, "form.manager", "group_sale_manager").await;
        let view = xmlid(&mut setup, "crm", "lead_form").await;
        setup.commit().await.unwrap();
        drop(setup);
        let policy = policy_orm(&db, &installed).await;
        let mut tx = policy
            .begin_with(
                erp_orm::UserId::new(manager).unwrap(),
                Context::new().with_company_id(world.company),
            )
            .await
            .unwrap();
        for state in ["open", "won", "lost"] {
            let env = tx.env();
            let form = erp_addon_web::metadata_test_support::test_form_readonly(
                &env,
                &mut tx,
                "crm.lead",
                Some(view),
                &[
                    ("state", ExprValue::str(state)),
                    ("kind", ExprValue::str("opportunity")),
                    ("team_id", ExprValue::Bool(true)),
                ],
            )
            .await
            .unwrap();
            for field in [
                "partner_id",
                "pipeline_id",
                "stage_id",
                "deal_currency_id",
                "deal_amount",
                "date_deadline",
                "forecast_category",
                "probability",
            ] {
                assert_eq!(form.get(field), Some(&(state != "open")), "{state} {field}");
            }
            for field in ["team_id", "salesperson_member_id"] {
                assert_eq!(form.get(field), Some(&(state == "lost")), "{state} {field}");
            }
            for field in [
                "name",
                "next_step",
                "description",
                "contact_role_ids",
                "source_id",
                "tag_ids",
                "priority",
                "mobile",
                "job_title",
                "salutation",
                "website",
                "street",
                "street2",
                "zip",
                "city",
                "state_id",
                "country_id",
            ] {
                assert_eq!(form.get(field), Some(&false), "{state} {field}");
            }
        }
        tx.rollback().await.unwrap();
    });
}

async fn membership(tx: &mut Transaction, seller: i64) -> i64 {
    tx.query(
        "SELECT id::int8 FROM crm_team_member WHERE user_id = $1::int8 AND active",
        &[&seller],
    )
    .await
    .unwrap()[0]
        .get(0)
}

/// Compare each shipped definition and its last edit separately, in stable XML ID order.
async fn crm_report_definitions(tx: &mut Transaction) -> Vec<(String, String)> {
    let rows = tx
        .query(
            "SELECT (data - 'write_uid' - 'write_date')::text,
                    jsonb_build_array(data->'write_uid', data->'write_date')::text
             FROM (
                 SELECT d.name, to_jsonb(r) AS data FROM reporting_report r
                 JOIN ir_model_data d ON d.model='reporting.report' AND d.res_id=r.id
                 WHERE d.module='crm'
                 UNION ALL
                 SELECT d.name, to_jsonb(c) FROM reporting_report_column c
                 JOIN ir_model_data d ON d.model='reporting.report.column' AND d.res_id=c.id
                 WHERE d.module='crm'
             ) definitions ORDER BY name",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 7, "two CRM reports and five columns");
    rows.iter().map(|row| (row.get(0), row.get(1))).collect()
}

#[test]
fn upgrading_crm_twice_keeps_bookings_and_checks_existing_custom_expressions() {
    run(async {
        let (_db, system, _) = cloned_sale_system().await;
        let modules = ["crm", "sale_crm"].map(|name| ModuleName::new(name).unwrap());
        let env = system.system_env(Context::new());
        let installed = Box::pin(system.button_immediate_install(&env, &modules))
            .await
            .unwrap();
        assert!(
            installed.post_commit.is_clean(),
            "{:?}",
            installed.post_commit
        );
        let mut tx = installed.orm.begin(SUPERUSER_ID).await.unwrap();
        let line = xmlid(&mut tx, "sale_crm", "forecast_bookings").await;
        let shipped = xmlid(&mut tx, "sale_crm", "forecast_booking_amount").await;
        // Two older labels need a real update. The other definitions must retain
        // their audit fields on both passes, and the repaired ones on the second.
        let expected = crm_report_definitions(&mut tx).await;
        for (model, name) in [
            ("reporting.report", "forecast_report"),
            ("reporting.report.column", "forecast_report_col_deals"),
        ] {
            let id = xmlid(&mut tx, "crm", name).await;
            tx.env()
                .records(model)
                .unwrap()
                .browse([id])
                .unwrap()
                .write(
                    &mut tx,
                    RawVals::new().set_cell("name", Cell::Str("Previous label".into())),
                )
                .await
                .unwrap();
        }
        tx.flush().await.unwrap();
        let mut before = crm_report_definitions(&mut tx).await;
        assert_eq!(
            before
                .iter()
                .zip(&expected)
                .filter(|(a, b)| a.0 != b.0)
                .count(),
            2
        );
        // Aggregates on a grouped line must select the same orders.
        let domain = tx
            .env()
            .records("reporting.report.expression")
            .unwrap()
            .browse([shipped])
            .unwrap()
            .cell(&mut tx, "domain")
            .await
            .unwrap();
        // A saved report designer expression has no module XML ID to reinstall or repair.
        let custom = tx
            .env()
            .records("reporting.report.expression")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("line_id", Cell::Id(line))
                        .set_cell("domain", domain)
                        .set_cell("label", Cell::Str("weighted".into()))
                        .set_cell("model", Cell::Str("sale.order".into()))
                        .set_cell("date_field", Cell::Str("date_order".into()))
                        .set_cell("field", Cell::Str("crm_booking_amount".into())),
                ],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        // The company renamed one shipped loss reason and archived another.
        for (name, field, value) in [
            ("loss_price", "name", Cell::Str("Too expensive".into())),
            ("loss_no_budget", "active", Cell::Bool(false)),
        ] {
            let reason = xmlid(&mut tx, "crm", name).await;
            tx.env()
                .records("crm.loss.reason")
                .unwrap()
                .browse([reason])
                .unwrap()
                .write(&mut tx, RawVals::new().set_cell(field, value))
                .await
                .unwrap();
        }
        tx.commit().await.unwrap();
        drop(installed);

        for _ in 0..2 {
            let upgraded = Box::pin(system.button_immediate_upgrade(&env, &modules))
                .await
                .unwrap();
            assert!(
                upgraded.post_commit.is_clean(),
                "{:?}",
                upgraded.post_commit
            );
            let order = upgraded.orm.registry().model("sale.order").unwrap();
            assert!(order.field("crm_booking_amount").is_some());
            let mut tx = upgraded.orm.begin(SUPERUSER_ID).await.unwrap();
            let after = crm_report_definitions(&mut tx).await;
            for ((old, new), original) in before.iter().zip(&after).zip(&expected) {
                assert!(
                    new.0 == original.0,
                    "CRM must restore the shipped definition"
                );
                assert_eq!(
                    old.0 == new.0,
                    old.1 == new.1,
                    "audit must follow real edits"
                );
            }
            before = after;
            let reasons = tx.env().records("crm.loss.reason").unwrap();
            let offered = reasons
                .search(&mut tx, &erp_sdk::Domain::TRUE)
                .await
                .unwrap();
            assert_eq!(
                offered.cells(&mut tx, "name").await.unwrap(),
                [
                    "Too expensive",
                    "Competitor chosen",
                    "No response",
                    "Requirements not met",
                    "Postponed",
                ]
                .map(|name| Cell::Str(name.into()))
            );
            assert_eq!(xmlid(&mut tx, "sale_crm", "forecast_bookings").await, line);
            assert_eq!(
                xmlid(&mut tx, "sale_crm", "forecast_booking_amount").await,
                shipped
            );
            for record in tx
                .env()
                .records("reporting.report.expression")
                .unwrap()
                .browse([shipped, custom])
                .unwrap()
                .iter()
            {
                assert_eq!(
                    record.cell(&mut tx, "line_id").await.unwrap(),
                    Cell::Id(line)
                );
                assert_eq!(
                    record.cell(&mut tx, "field").await.unwrap(),
                    Cell::Str("crm_booking_amount".into())
                );
            }
            tx.rollback().await.unwrap();
        }

        // Simulate a saved definition from a previous release whose field truly disappeared.
        // Ordinary current-version writes would refuse it before an upgrade could see it.
        let loaded = system.load().await.unwrap();
        let mut tx = loaded.orm.begin(SUPERUSER_ID).await.unwrap();
        tx.execute(
            "UPDATE reporting_report_expression SET field='retired_booking_amount' WHERE id=$1",
            &[&custom],
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        let failure = Box::pin(system.button_immediate_upgrade(&env, &modules))
            .await
            .expect_err("a permanently invalid saved field must block the upgrade");
        let message = erp_testkit::error_chain(&failure);
        assert!(message.contains("retired_booking_amount"), "{message}");
    });
}

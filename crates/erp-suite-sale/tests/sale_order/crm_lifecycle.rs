// SPDX-License-Identifier: MIT OR Apache-2.0
//! Installation, workflow rollback, repeated qualification and two-session sales ownership.
use super::*;

pub(super) async fn install_crm() -> (TestDb, Orm) {
    let (db, system, _) = cloned_sale_system().await;
    let installed = Box::pin(system.button_immediate_install(
        &system.system_env(Context::new()),
        &[ModuleName::new("crm").unwrap()],
    ))
    .await
    .unwrap();
    assert!(installed.post_commit.is_clean());
    (db, installed.orm)
}

fn action_record(action: &Value) -> i64 {
    match action {
        Value::Json(j) => j["res_id"].as_i64().expect("form record"),
        Value::Map(m) => match m.get("res_id") {
            Some(Value::Int(id)) => *id,
            _ => panic!("missing form record"),
        },
        _ => panic!("expected a window action"),
    }
}

/// Mark `deal` as lost for a shipped reason, without a note.
pub(super) async fn lose(tx: &mut Transaction, deal: &Records) {
    let reason = xmlid(tx, "crm", "loss_no_response").await;
    let _: () = deal
        .call(tx, "action_lose", (reason, None::<String>))
        .await
        .unwrap();
}

async fn qualify_business_twice(tx: &mut Transaction, env: &erp_sdk::Env) {
    let leads = env.records("crm.lead").unwrap();
    let wizards = env.records("crm.qualify.wizard").unwrap();
    let initial = RawVals::new()
        .set_cell("name", Cell::Str("Office equipment".into()))
        .set_cell("company_name", Cell::Str("Example Business".into()))
        .set_cell(
            "contact_name",
            Cell::Str("Purchasing representative".into()),
        )
        .set_cell("email", Cell::Str("Purchasing@Example.test".into()))
        .set_cell("phone", Cell::Str("+62 21 555 0100".into()));
    let first = leads.create(tx, vec![initial]).await.unwrap();
    let action: Value = first.call(tx, "action_qualify", ()).await.unwrap();
    let wizard = wizards.browse([action_record(&action)]).unwrap();
    assert_eq!(
        wizard.cell(tx, "choice").await.unwrap(),
        Cell::Str("business".into())
    );
    let _: Value = wizard.call(tx, "action_convert", ()).await.unwrap();
    let account = first.related(tx, "partner_id").await.unwrap();
    assert_eq!(
        account.cell(tx, "crm_is_business").await.unwrap(),
        Cell::Bool(true)
    );
    let role = first.related(tx, "contact_role_ids").await.unwrap();
    let contact = role
        .ensure_one()
        .unwrap()
        .related(tx, "partner_id")
        .await
        .unwrap();
    assert_ne!(contact.int().unwrap(), account.int().unwrap());
    assert_eq!(
        contact.cell(tx, "parent_id").await.unwrap(),
        Cell::Id(account.int().unwrap())
    );
    assert_eq!(
        account.cell(tx, "is_company").await.unwrap(),
        Cell::Bool(true)
    );
    for partner in [&account, &contact] {
        assert_eq!(text(tx, partner, "email").await, "Purchasing@Example.test");
        assert_eq!(text(tx, partner, "phone").await, "+62 21 555 0100");
    }
    let action: Value = first.call(tx, "action_create_quotation", ()).await.unwrap();
    let quote = env
        .records("sale.order")
        .unwrap()
        .browse([action_record(&action)])
        .unwrap();
    let action: Value = quote
        .call(tx, "action_prepare_quotation_email", ())
        .await
        .unwrap();
    let dialog = env
        .records("sale.quotation.send")
        .unwrap()
        .browse([action_record(&action)])
        .unwrap();
    assert_eq!(
        text(tx, &dialog, "email_to").await,
        "Purchasing@Example.test"
    );

    // The account and its contact both match now; the contact wrote the enquiry.
    let repeat = leads
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("name", Cell::Str("Additional office equipment".into()))
                    .set_cell("email", Cell::Str("purchasing@example.test".into())),
            ],
        )
        .await
        .unwrap();
    let action: Value = repeat.call(tx, "action_qualify", ()).await.unwrap();
    let wizard = wizards.browse([action_record(&action)]).unwrap();
    assert_eq!(
        wizard.cell(tx, "choice").await.unwrap(),
        Cell::Str("existing".into())
    );
    assert_eq!(
        wizard.cell(tx, "partner_id").await.unwrap(),
        Cell::Id(contact.int().unwrap())
    );
    let _: Value = wizard.call(tx, "action_convert", ()).await.unwrap();
    let _: Value = wizard.call(tx, "action_convert", ()).await.unwrap();
    assert_eq!(
        repeat.cell(tx, "partner_id").await.unwrap(),
        Cell::Id(account.int().unwrap())
    );
    let repeated_role = repeat.related(tx, "contact_role_ids").await.unwrap();
    assert_eq!(
        repeated_role
            .ensure_one()
            .unwrap()
            .cell(tx, "partner_id")
            .await
            .unwrap(),
        Cell::Id(contact.int().unwrap())
    );
}

/// Several contacts share the email of each enquiry. The first is an individual account; the
/// others are its contacts or addresses (an import can empty the type), or an account of their own
/// (`None`).
async fn qualify_proposes_only_the_one_person_of_an_account(
    tx: &mut Transaction,
    env: &erp_sdk::Env,
) {
    for (case, others, proposed) in [
        ("address", vec![Some("delivery")], None),
        ("person", vec![Some("delivery"), Some("contact")], Some(1)),
        ("untyped", vec![Some("delivery"), Some("")], Some(1)),
        ("people", vec![Some("contact"), Some("contact")], None),
        ("accounts", vec![Some("contact"), None], None),
    ] {
        let named = || {
            RawVals::new()
                .set_cell("name", Cell::Str(case.into()))
                .set_cell("email", Cell::Str(format!("{case}@example.test").into()))
        };
        let account = partner(tx, named()).await;
        let mut matching = Vec::new();
        for kind in others {
            let vals = match kind {
                Some(kind) => named().set_cell("parent_id", Cell::Id(account)).set_cell(
                    "type",
                    if kind.is_empty() {
                        Cell::Null
                    } else {
                        Cell::Str(kind.into())
                    },
                ),
                None => named(),
            };
            matching.push(partner(tx, vals).await);
        }
        let lead = env
            .records("crm.lead")
            .unwrap()
            .create(tx, vec![named()])
            .await
            .unwrap();
        let action: Value = lead.call(tx, "action_qualify", ()).await.unwrap();
        let wizard = env
            .records("crm.qualify.wizard")
            .unwrap()
            .browse([action_record(&action)])
            .unwrap();
        assert_eq!(text(tx, &wizard, "choice").await, "existing", "{case}");
        assert_eq!(
            many2one(tx, &wizard, "partner_id").await,
            proposed.map(|index: usize| matching[index]),
            "{case}"
        );
    }
}

#[test]
fn qualification_preserves_the_deal_and_enforces_stage_requirements_on_write() {
    run(async {
        let (_db, orm) = install_crm().await;
        let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
            .await
            .unwrap();
        let world = world(&mut tx).await;
        let env = tx.env().with_company(world.company).unwrap();
        let leads = env.records("crm.lead").unwrap();
        qualify_business_twice(&mut tx, &env).await;
        qualify_proposes_only_the_one_person_of_an_account(&mut tx, &env).await;
        let expected_stage = xmlid(&mut tx, "crm", "stage_prospect").await;
        let expected_pipeline = xmlid(&mut tx, "crm", "pipeline_direct").await;
        let Cell::Id(currency) = env
            .records("res.company")
            .unwrap()
            .browse([world.company])
            .unwrap()
            .cell(&mut tx, "currency_id")
            .await
            .unwrap()
        else {
            panic!("company currency");
        };
        let want = [
            "stage_id",
            "pipeline_id",
            "probability",
            "forecast_category",
            "deal_currency_id",
        ]
        .map(str::to_owned)
        .to_vec();
        let defaults: erp_sdk::ValueMap = leads
            .call(&mut tx, "default_get", (want.clone(),))
            .await
            .unwrap();
        assert_eq!(defaults["stage_id"], Value::Int(expected_stage));
        assert_eq!(defaults["pipeline_id"], Value::Int(expected_pipeline));
        assert_eq!(defaults["deal_currency_id"], Value::Int(currency));
        assert_eq!(defaults["probability"], Value::Int(10));
        let channel = env
            .records("crm.pipeline")
            .unwrap()
            .create(
                &mut tx,
                vec![RawVals::new().set_cell("name", Cell::Str("Channel".into()))],
            )
            .await
            .unwrap();
        let channel_stage = env
            .records("crm.stage")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Prospecting".into()))
                        .set_cell("pipeline_id", Cell::Id(channel.int().unwrap()))
                        .set_cell("probability", Cell::Int(42)),
                ],
            )
            .await
            .unwrap();
        let map = |entries: Vec<(String, Value)>| {
            Value::Map(std::sync::Arc::new(
                entries.into_iter().collect::<erp_sdk::ValueMap>(),
            ))
        };
        let spec = map(want
            .iter()
            .map(|field| (field.clone(), map(Vec::new())))
            .collect());
        let values = map(vec![
            ("company_id".to_owned(), Value::Int(world.company)),
            ("stage_id".to_owned(), Value::Int(expected_stage)),
            ("pipeline_id".to_owned(), Value::Int(channel.int().unwrap())),
        ]);
        let changed = leads
            .web_call(
                &mut tx,
                "onchange",
                &map(vec![
                    ("values".to_owned(), values),
                    (
                        "field_names".to_owned(),
                        Value::list([Value::str("pipeline_id")]),
                    ),
                    ("fields_spec".to_owned(), spec),
                ]),
            )
            .await
            .unwrap();
        let result = changed.dict().unwrap().get("value").unwrap();
        assert_eq!(
            result.dict().unwrap().get("stage_id").unwrap(),
            Value::Int(channel_stage.int().unwrap())
        );
        let team = env
            .records("crm.team")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Channel sales".into()))
                        .set_cell("crm_pipeline_id", Cell::Id(channel.int().unwrap()))
                        .set_commands("crm_pipeline_ids", [Command::set([id(expected_pipeline)])]),
                ],
            )
            .await
            .unwrap();
        let intake = leads.with_context([("default_team_id", Value::Int(team.int().unwrap()))]);
        let legacy = intake
            .create(
                &mut tx,
                vec![
                    RawVals::new().set_cell("name", Cell::Str("Historical channel enquiry".into())),
                ],
            )
            .await
            .unwrap();
        channel
            .write(
                &mut tx,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        assert_eq!(
            legacy.cell(&mut tx, "pipeline_id").await.unwrap(),
            Cell::Id(channel.int().unwrap())
        );
        let current = intake
            .default_get(&mut tx, &["pipeline_id", "stage_id"])
            .await
            .unwrap();
        assert_eq!(current["pipeline_id"], Value::Int(expected_pipeline));
        assert_eq!(current["stage_id"], Value::Int(expected_stage));
        assert!(
            tx.savepoint(async |tx| intake
                .create(
                    tx,
                    vec![
                        RawVals::new()
                            .set_cell("name", Cell::Str("Archived channel enquiry".into()))
                            .set_cell("pipeline_id", Cell::Id(channel.int().unwrap()))
                    ]
                )
                .await)
                .await
                .is_err()
        );
        team.write(
            &mut tx,
            RawVals::new().set_commands("crm_pipeline_ids", [Command::set(Vec::<RecId>::new())]),
        )
        .await
        .unwrap();
        assert!(intake.default_get(&mut tx, &["pipeline_id"]).await.is_err());
        team.write(
            &mut tx,
            RawVals::new().set_cell("active", Cell::Bool(false)),
        )
        .await
        .unwrap();
        let lead = leads
            .with_env(env.with_context([("default_probability", Value::Int(26))]))
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Independent buyer".into()))
                        .set_cell("contact_name", Cell::Str("Buyer".into()))
                        .set_cell("phone", Cell::Str("+62 123 456789".into())),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            lead.cell(&mut tx, "probability").await.unwrap(),
            Cell::Int(26)
        );
        let amount = erp_fields::Decimal::from(160);
        let stage = xmlid(&mut tx, "crm", "stage_negotiate").await;
        let wizard_action: Value = lead.call(&mut tx, "action_qualify", ()).await.unwrap();
        let wizard = env
            .records("crm.qualify.wizard")
            .unwrap()
            .browse([action_record(&wizard_action)])
            .unwrap();
        let action: Value = wizard.call(&mut tx, "action_convert", ()).await.unwrap();
        assert_eq!(action_record(&action), lead.int().unwrap());
        let customer = lead.cell(&mut tx, "partner_id").await.unwrap();
        assert!(matches!(customer, Cell::Id(_)));
        let again: Value = wizard.call(&mut tx, "action_convert", ()).await.unwrap();
        assert_eq!(action_record(&again), lead.int().unwrap());
        assert_eq!(lead.cell(&mut tx, "partner_id").await.unwrap(), customer);
        assert_eq!(
            lead.cell(&mut tx, "originated_as_lead").await.unwrap(),
            Cell::Bool(true)
        );
        let initial_stage = lead.cell(&mut tx, "stage_id").await.unwrap();
        assert!(
            tx.savepoint(async |tx| lead
                .write(tx, RawVals::new().set_cell("stage_id", Cell::Id(stage)))
                .await)
                .await
                .is_err()
        );
        assert_eq!(lead.cell(&mut tx, "stage_id").await.unwrap(), initial_stage);
        lead.write(
            &mut tx,
            RawVals::new()
                .set_cell("stage_id", Cell::Id(stage))
                .set_cell("probability", Cell::Int(68))
                .set_cell("date_deadline", Cell::Date(erp_fields::Date::today()))
                .set_cell("expected_revenue", Cell::Decimal(amount)),
        )
        .await
        .unwrap();
        assert_eq!(
            lead.cell(&mut tx, "probability").await.unwrap(),
            Cell::Int(68)
        );
        assert_eq!(
            lead.cell(&mut tx, "forecast_category").await.unwrap(),
            Cell::Str("commit".into())
        );
        // A manual win needs an accountable salesperson; automatic confirmation may supply one.
        assert!(
            tx.savepoint(async |tx| lead
                .call::<_, ()>(tx, "action_win", ("Signed contract".to_owned(),))
                .await)
                .await
                .is_err()
        );
        admin(&mut tx).await;
        let seller = user(&mut tx, "crm.manual.winner", "group_sale_salesman").await;
        lead.write(
            &mut tx,
            RawVals::new().set_cell("user_id", Cell::Id(seller)),
        )
        .await
        .unwrap();
        let _: () = lead
            .call(
                &mut tx,
                "action_win",
                ("Signed order outside ERP".to_owned(),),
            )
            .await
            .unwrap();
        assert_eq!(
            lead.cell(&mut tx, "won_amount").await.unwrap(),
            Cell::Decimal(amount)
        );
        // The outcome is separate from the stage: a win stays where it was decided.
        assert_eq!(
            lead.cell(&mut tx, "stage_id").await.unwrap(),
            Cell::Id(stage)
        );
        let _: () = lead
            .call(&mut tx, "action_win", ("Retry".to_owned(),))
            .await
            .unwrap();
        assert_eq!(lead.cell(&mut tx, "won_count").await.unwrap(), Cell::Int(1));
        let _: () = lead.call(&mut tx, "action_reopen", ()).await.unwrap();
        assert_eq!(lead.cell(&mut tx, "won_count").await.unwrap(), Cell::Int(0));
        assert_eq!(
            lead.cell(&mut tx, "state").await.unwrap(),
            Cell::Str("open".into())
        );
        let history = env
            .records("crm.stage.history")
            .unwrap()
            .search(
                &mut tx,
                &erp_sdk::Domain::field("lead_id")
                    .unwrap()
                    .eq(lead.int().unwrap()),
            )
            .await
            .unwrap();
        assert_eq!(history.len(), 3);
        let retained = env
            .records("crm.stage.history")
            .unwrap()
            .search(
                &mut tx,
                &(erp_sdk::Domain::field("lead_id")
                    .unwrap()
                    .eq(lead.int().unwrap())
                    & erp_sdk::Domain::field("outcome").unwrap().eq("won")),
            )
            .await
            .unwrap();
        assert_eq!(
            retained
                .ensure_one()
                .unwrap()
                .cell(&mut tx, "closing_amount")
                .await
                .unwrap(),
            Cell::Decimal(amount)
        );
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_second_claim_cannot_steal_a_locked_or_already_owned_lead() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let first = user(&mut setup, "crm.claim.one", "group_sale_salesman").await;
        let second = user(&mut setup, "crm.claim.two", "group_sale_salesman").await;
        let tid = team(&mut setup, "Shared inbox", first).await;
        setup
            .env()
            .records("crm.team.member")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("crm_team_id", Cell::Id(tid))
                        .set_cell("user_id", Cell::Id(second)),
                ],
            )
            .await
            .unwrap();
        let queue = setup
            .env()
            .with_company(w.company)
            .unwrap()
            .records("crm.lead")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Shared queue".into()))
                        .set_cell("team_id", Cell::Id(tid)),
                ],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let ctx = Context::new().with_company_id(w.company);
        let mut left = orm
            .begin_with(erp_orm::UserId::new(first).unwrap(), ctx.clone())
            .await
            .unwrap();
        let mut right = orm
            .begin_with(erp_orm::UserId::new(second).unwrap(), ctx.clone())
            .await
            .unwrap();
        let a = left
            .env()
            .records("crm.lead")
            .unwrap()
            .browse([queue])
            .unwrap();
        let b = right
            .env()
            .records("crm.lead")
            .unwrap()
            .browse([queue])
            .unwrap();
        let _: () = a.call(&mut left, "action_claim", ()).await.unwrap();
        let err = b
            .call::<_, ()>(&mut right, "action_claim", ())
            .await
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Lock);
        right.rollback().await.unwrap();
        drop(right);
        left.commit().await.unwrap();
        drop(left);
        let mut retry = orm
            .begin_with(erp_orm::UserId::new(second).unwrap(), ctx)
            .await
            .unwrap();
        let b = retry
            .env()
            .records("crm.lead")
            .unwrap()
            .browse([queue])
            .unwrap();
        assert!(
            b.call::<_, ()>(&mut retry, "action_claim", ())
                .await
                .is_err()
        );
        retry.rollback().await.unwrap();
        drop(retry);
        let mut audit = installed.begin(SUPERUSER_ID).await.unwrap();
        assert_eq!(
            audit
                .env()
                .records("crm.lead")
                .unwrap()
                .browse([queue])
                .unwrap()
                .cell(&mut audit, "user_id")
                .await
                .unwrap(),
            Cell::Id(first)
        );
        audit.rollback().await.unwrap();
    });
}

#[test]
fn routing_uses_the_matching_team_and_never_exposes_another_companys_pipeline() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let first = user(&mut setup, "route.first", "group_sale_salesman_all_leads").await;
        let second = user(&mut setup, "route.second", "group_sale_salesman").await;
        let team_id = team(&mut setup, "Distribution", first).await;
        let env = setup.env().with_company(w.company).unwrap();
        let second_member = env
            .records("crm.team.member")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("crm_team_id", Cell::Id(team_id))
                        .set_cell("user_id", Cell::Id(second)),
                ],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        let rule = env
            .records("crm.rule")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Web enquiries".into()))
                        .set_cell("source", Cell::Str("Web".into()))
                        .set_cell("team_id", Cell::Id(team_id))
                        .set_cell("company_id", Cell::Id(w.company))
                        .set_cell("points", Cell::Int(35)),
                ],
            )
            .await
            .unwrap();
        let leads = env.records("crm.lead").unwrap();
        let routed = leads
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Web prospect 1".into()))
                        .set_cell("source", Cell::Str("web".into())),
                    RawVals::new()
                        .set_cell("name", Cell::Str("Web prospect 2".into()))
                        .set_cell("source", Cell::Str(" Web ".into())),
                ],
            )
            .await
            .unwrap();
        let mut assignees = routed.cells(&mut setup, "user_id").await.unwrap();
        assert_eq!(assignees.remove(0), Cell::Id(first));
        assert_eq!(assignees, vec![Cell::Id(second)]);
        assert_eq!(
            routed.cells(&mut setup, "score").await.unwrap(),
            vec![Cell::Int(35); 2]
        );
        // Action defaults participate in routing exactly as values entered on the form.
        let defaulted = leads.with_context([("default_source", Value::str("web"))]);
        let r = defaulted
            .create(
                &mut setup,
                vec![RawVals::new().set_cell("name", Cell::Str("Inbound from campaign".into()))],
            )
            .await
            .unwrap();
        assert_eq!(
            r.cell(&mut setup, "user_id").await.unwrap(),
            Cell::Id(first)
        );
        assert_eq!(
            rule.cell(&mut setup, "cursor_position").await.unwrap(),
            Cell::Int(1)
        );
        rule.write(&mut setup, RawVals::new().set_cell("points", Cell::Int(12)))
            .await
            .unwrap();
        assert_eq!(
            routed.cells(&mut setup, "score").await.unwrap(),
            vec![Cell::Int(12); 2]
        );
        env.records("crm.team")
            .unwrap()
            .browse([team_id])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        let queued = defaulted
            .create(
                &mut setup,
                vec![
                    RawVals::new().set_cell("name", Cell::Str("Inbound after team archive".into())),
                ],
            )
            .await
            .unwrap();
        assert_ne!(
            queued.cell(&mut setup, "team_id").await.unwrap(),
            Cell::Id(team_id)
        );
        assert_eq!(
            queued.cell(&mut setup, "user_id").await.unwrap(),
            Cell::Null
        );
        assert_eq!(
            queued.cell(&mut setup, "score").await.unwrap(),
            Cell::Int(12)
        );
        env.records("crm.team")
            .unwrap()
            .browse([team_id])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_cell("active", Cell::Bool(true)),
            )
            .await
            .unwrap();
        let companies = setup.env().records("res.company").unwrap();
        let currency = companies
            .browse([w.company])
            .unwrap()
            .cell(&mut setup, "currency_id")
            .await
            .unwrap();
        let other = companies
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Other CRM tenant".into()))
                        .set_cell("currency_id", currency),
                ],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        let other_env = env.with_company(other).unwrap();
        let foreign = other_env
            .records("crm.lead")
            .unwrap()
            .create(
                &mut setup,
                vec![RawVals::new().set_cell("name", Cell::Str("Private opportunity".into()))],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        setup.commit().await.unwrap();
        let orm = policy_orm(&db, &installed).await;
        let mut personal = orm
            .begin_with(
                erp_orm::UserId::new(second).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let intake = personal.env().records("crm.lead").unwrap();
        let interactive = intake.with_context([("crm_personal_form", Value::Bool(true))]);
        let mut own = interactive
            .default_get(&mut personal, &["user_id"])
            .await
            .unwrap();
        assert_eq!(own.get("user_id"), Some(&Value::Int(second)));
        own.insert("name".to_owned(), Value::str("Personal lead"));
        own.insert("source".to_owned(), Value::str("Web"));
        let own = interactive
            .web_save(
                &mut personal,
                erp_orm::WebSave {
                    vals: own,
                    specification: erp_orm::Spec::new().field("user_id").field("name"),
                    next_id: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            own[0].dict().unwrap().get("user_id").unwrap(),
            Value::Int(second)
        );
        assert_eq!(
            own[0].dict().unwrap().get("name").unwrap(),
            Value::str("Personal lead")
        );
        let from_rep = intake
            .with_context([
                ("default_source", Value::str("web")),
                ("crm_personal_form", Value::Bool(true)),
                ("import_file", Value::Bool(true)),
            ])
            .create(
                &mut personal,
                vec![
                    RawVals::new().set_cell("name", Cell::Str("Submitted by sales".into())),
                    RawVals::new().set_cell("name", Cell::Str("Submitted for a colleague".into())),
                ],
            )
            .await
            .unwrap();
        let mine = intake
            .search(
                &mut personal,
                &erp_sdk::Domain::condition("id", erp_sdk::Operator::In, from_rep.ids()).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(
            mine.ensure_one()
                .unwrap()
                .cell(&mut personal, "user_id")
                .await
                .unwrap(),
            Cell::Id(second)
        );
        let from_rep = from_rep.ids();
        let submitted_name = "Routed wizard submission for colleague";
        let submitted = erp_sdk::Domain::field("name").unwrap().eq(submitted_name);
        for name in ["Routed wizard submission for self", submitted_name] {
            let wizard = personal
                .env()
                .records("crm.submit.wizard")
                .unwrap()
                .create(
                    &mut personal,
                    vec![
                        RawVals::new()
                            .set_cell("name", Cell::Str(name.into()))
                            .set_cell("source", Cell::Str("Web".into())),
                    ],
                )
                .await
                .unwrap();
            let receipt: Value = wizard
                .call(&mut personal, "action_submit", ())
                .await
                .unwrap();
            let Value::Json(body) = &receipt else {
                panic!("submission receipt")
            };
            assert_eq!(body["tag"], "display_notification");
            assert!(body.get("res_id").is_none());
            let again: Value = wizard
                .call(&mut personal, "action_submit", ())
                .await
                .unwrap();
            assert_eq!(receipt, again);
            assert!(
                personal
                    .savepoint(async |tx| {
                        wizard
                            .write(
                                tx,
                                RawVals::new()
                                    .set_cell("name", Cell::Str("Changed after submission".into())),
                            )
                            .await
                    })
                    .await
                    .is_err()
            );
        }
        assert_eq!(
            intake
                .search_count(&mut personal, &submitted, None)
                .await
                .unwrap(),
            0
        );
        personal.commit().await.unwrap();
        let mut active = orm
            .begin_with(
                erp_orm::UserId::new(first).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let visible = active
            .env()
            .records("crm.lead")
            .unwrap()
            .search(
                &mut active,
                &erp_sdk::Domain::condition(
                    "id",
                    erp_sdk::Operator::In,
                    [routed.ids(), vec![foreign]].concat(),
                )
                .unwrap(),
            )
            .await
            .unwrap()
            .ids();
        assert_eq!(visible.len(), 2);
        assert!(!visible.contains(&foreign));
        let received = active
            .env()
            .records("crm.lead")
            .unwrap()
            .search(&mut active, &submitted)
            .await
            .unwrap();
        assert_eq!(
            received
                .ensure_one()
                .unwrap()
                .cell(&mut active, "user_id")
                .await
                .unwrap(),
            Cell::Id(first)
        );
        let owners = active
            .env()
            .records("crm.lead")
            .unwrap()
            .browse(from_rep)
            .unwrap()
            .cells(&mut active, "user_id")
            .await
            .unwrap();
        assert!(owners.contains(&Cell::Id(first)));
        assert!(owners.contains(&Cell::Id(second)));
        // A sales manager can assign from the visible team directory without reading private accounts.
        let assigned = active
            .env()
            .records("crm.lead")
            .unwrap()
            .browse([routed.ids()[0]])
            .unwrap();
        assigned
            .write(
                &mut active,
                RawVals::new().set_cell("salesperson_member_id", Cell::Id(second_member)),
            )
            .await
            .unwrap();
        assert_eq!(
            assigned.cell(&mut active, "user_id").await.unwrap(),
            Cell::Id(second)
        );
        assert_eq!(
            assigned.cell(&mut active, "team_id").await.unwrap(),
            Cell::Id(team_id)
        );
        active.rollback().await.unwrap();
    });
}

#[test]
fn a_duplicate_is_an_open_deal_without_the_outcome_of_the_original() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let seller = user(&mut setup, "crm.duplicate", "group_sale_salesman").await;
        let team_id = team(&mut setup, "Branches", seller).await;
        let first = xmlid(&mut setup, "crm", "stage_prospect").await;
        let late = xmlid(&mut setup, "crm", "stage_negotiate").await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm
            .begin_with(
                erp_orm::UserId::new(seller).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let env = tx.env();
        for (kind, outcome) in [
            ("lead", None),
            ("opportunity", None),
            ("opportunity", Some("won")),
            ("opportunity", Some("lost")),
        ] {
            let original = env
                .records("crm.lead")
                .unwrap()
                .create(
                    &mut tx,
                    vec![
                        RawVals::new()
                            .set_cell("name", Cell::Str("Service contract".into()))
                            .set_cell("kind", Cell::Str(kind.into()))
                            .set_cell("user_id", Cell::Id(seller))
                            .set_cell("team_id", Cell::Id(team_id))
                            .set_cell("partner_id", Cell::Id(w.customer))
                            .set_cell("phone", Cell::Str("+62 812 3456 7890".into()))
                            .set_cell("description", Cell::Str("<p>Wants two visits</p>".into()))
                            .set_cell("date_deadline", Cell::Date(erp_fields::Date::today()))
                            .set_cell("deal_amount", Cell::Decimal(120_000_000.into())),
                    ],
                )
                .await
                .unwrap();
            original
                .write(&mut tx, RawVals::new().set_cell("stage_id", Cell::Id(late)))
                .await
                .unwrap();
            env.records("crm.lead.contact")
                .unwrap()
                .create(
                    &mut tx,
                    vec![
                        RawVals::new()
                            .set_cell("lead_id", Cell::Id(original.int().unwrap()))
                            .set_cell("partner_id", Cell::Id(w.customer)),
                    ],
                )
                .await
                .unwrap();
            for (field, expected) in [
                ("probability", Cell::Int(85)),
                ("forecast_category", Cell::Str("commit".into())),
            ] {
                assert_eq!(
                    original.cell(&mut tx, field).await.unwrap(),
                    expected,
                    "{kind} {outcome:?} {field}"
                );
            }
            match outcome {
                Some("won") => original
                    .call::<_, ()>(&mut tx, "action_win", ("Decided".to_owned(),))
                    .await
                    .unwrap(),
                Some(_) => lose(&mut tx, &original).await,
                None => {}
            }
            let copy = original.copy(&mut tx, None).await.unwrap();
            assert_ne!(copy.ids(), original.ids());
            for field in [
                "kind",
                "partner_id",
                "phone",
                "description",
                "deal_amount",
                "deal_currency_id",
                "expected_revenue",
                "date_deadline",
                "pipeline_id",
                "user_id",
                "team_id",
            ] {
                assert_eq!(
                    copy.cell(&mut tx, field).await.unwrap(),
                    original.cell(&mut tx, field).await.unwrap(),
                    "{kind} {outcome:?} {field}"
                );
            }
            for (field, expected) in [
                ("state", Cell::Str("open".into())),
                ("stage_id", Cell::Id(first)),
                ("forecast_category", Cell::Str("pipeline".into())),
                ("probability", Cell::Int(10)),
                ("weighted_revenue", Cell::Decimal(12_000_000.into())),
                ("originated_as_lead", Cell::Bool(kind == "lead")),
                ("closed_date", Cell::Null),
                ("close_reason", Cell::Null),
                ("lost_reason_id", Cell::Null),
                ("won_user_id", Cell::Null),
                ("won_team_id", Cell::Null),
                ("won_currency_id", Cell::Null),
                ("won_rate", Cell::Null),
                ("won_count", Cell::Int(0)),
            ] {
                assert_eq!(
                    copy.cell(&mut tx, field).await.unwrap(),
                    expected,
                    "{kind} {outcome:?} {field}"
                );
            }
            assert!(!matches!(
                copy.cell(&mut tx, "won_amount").await.unwrap(),
                Cell::Decimal(amount) if amount != erp_fields::Decimal::ZERO
            ));
            let contact = copy.related(&mut tx, "contact_role_ids").await.unwrap();
            let contact = contact.ensure_one().unwrap();
            assert_eq!(
                contact.cell(&mut tx, "partner_id").await.unwrap(),
                Cell::Id(w.customer)
            );
            let visit = copy.related(&mut tx, "history_ids").await.unwrap();
            let visit = visit.ensure_one().unwrap();
            assert_eq!(visit.cell(&mut tx, "exited_at").await.unwrap(), Cell::Null);
            assert_eq!(
                visit.cell(&mut tx, "stage_id").await.unwrap(),
                Cell::Id(first)
            );
        }
        tx.rollback().await.unwrap();
    });
}

/// The values the form of a new record saves: every default, and empty for the other fields.
async fn new_form(tx: &mut Transaction, model: &Records) -> erp_sdk::ValueMap {
    let fields = [
        "kind",
        "company_id",
        "team_id",
        "user_id",
        "salesperson_member_id",
        "pipeline_id",
        "stage_id",
        "probability",
        "forecast_category",
        "deal_currency_id",
        "deal_amount",
    ];
    let mut values = model.default_get(tx, &fields).await.unwrap();
    for field in fields {
        values.entry(field.to_owned()).or_insert(Value::False);
    }
    values
}

#[test]
fn rules_assign_a_lead_typed_by_a_manager_and_the_salesperson_brings_the_team() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let manager = user(&mut setup, "crm.north.manager", "group_sale_manager").await;
        let seller = user(&mut setup, "crm.south.seller", "group_sale_salesman").await;
        let north = team(&mut setup, "North", manager).await;
        let south = team(&mut setup, "South", seller).await;
        let env = setup.env().with_company(w.company).unwrap();
        env.records("crm.rule")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Web to South".into()))
                        .set_cell("source", Cell::Str("Web".into()))
                        .set_cell("team_id", Cell::Id(south))
                        .set_cell("company_id", Cell::Id(w.company)),
                ],
            )
            .await
            .unwrap();
        let projects = env
            .records("crm.pipeline")
            .unwrap()
            .create(
                &mut setup,
                vec![RawVals::new().set_cell("name", Cell::Str("Projects".into()))],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        let survey = env
            .records("crm.stage")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Survey".into()))
                        .set_cell("pipeline_id", Cell::Id(projects))
                        .set_cell("probability", Cell::Int(35)),
                ],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        let direct = xmlid(&mut setup, "crm", "pipeline_direct").await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm
            .begin_with(
                erp_orm::UserId::new(manager).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let leads = tx.env().records("crm.lead").unwrap();
        let membership = tx
            .env()
            .records("crm.team.member")
            .unwrap()
            .search(
                &mut tx,
                &erp_sdk::Domain::field("user_id").unwrap().eq(seller),
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        let form = leads.with_context([("default_kind", Value::str("lead"))]);
        let typed = async |tx: &mut Transaction, source: &str, team: Option<i64>| {
            let mut values = new_form(tx, &form).await;
            values.insert("name".to_owned(), Value::str("Typed enquiry"));
            values.insert("source".to_owned(), Value::str(source));
            if let Some(team) = team {
                values.insert("team_id".to_owned(), Value::Int(team));
            }
            let saved = form
                .web_save(
                    tx,
                    erp_orm::WebSave {
                        vals: values,
                        specification: erp_orm::Spec::new().field("name"),
                        next_id: None,
                    },
                )
                .await
                .unwrap();
            let Value::Int(lead) = saved[0].dict().unwrap().get("id").unwrap() else {
                panic!("a saved lead has an id");
            };
            leads.browse([lead]).unwrap()
        };

        let routed = typed(&mut tx, "web", None).await;
        for (field, expected) in [
            ("team_id", Cell::Id(south)),
            ("user_id", Cell::Id(seller)),
            ("salesperson_member_id", Cell::Id(membership)),
            ("pipeline_id", Cell::Id(direct)),
            ("probability", Cell::Int(10)),
        ] {
            assert_eq!(routed.cell(&mut tx, field).await.unwrap(), expected);
        }
        // A team chosen on the form stays, and so does the submitter's team without a rule.
        let chosen = typed(&mut tx, "web", Some(north)).await;
        let unmatched = typed(&mut tx, "Phone", None).await;
        for lead in [chosen, unmatched] {
            assert_eq!(many2one(&mut tx, &lead, "team_id").await, Some(north));
            assert_eq!(many2one(&mut tx, &lead, "user_id").await, None);
        }

        // The team of the rule works in its own pipeline, not in the one the form proposed.
        tx.env()
            .records("crm.team")
            .unwrap()
            .browse([south])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_cell("crm_pipeline_id", Cell::Id(projects)),
            )
            .await
            .unwrap();
        let moved = typed(&mut tx, "web", None).await;
        for (field, expected) in [
            ("team_id", Cell::Id(south)),
            ("user_id", Cell::Id(seller)),
            ("pipeline_id", Cell::Id(projects)),
            ("stage_id", Cell::Id(survey)),
            ("probability", Cell::Int(35)),
        ] {
            assert_eq!(moved.cell(&mut tx, field).await.unwrap(), expected);
        }

        // An opportunity still starts in the manager's own team, unless it names a salesperson.
        let opportunities = leads.with_context([("default_kind", Value::str("opportunity"))]);
        assert_eq!(
            opportunities
                .default_get(&mut tx, &["team_id"])
                .await
                .unwrap()
                .get("team_id"),
            Some(&Value::Int(north))
        );
        let imported = leads
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Imported deal".into()))
                        .set_cell("kind", Cell::Str("opportunity".into()))
                        .set_cell("deal_amount", Cell::Decimal(10.into()))
                        .set_cell("user_id", Cell::Id(seller)),
                    RawVals::new()
                        .set_cell("name", Cell::Str("Unowned deal".into()))
                        .set_cell("kind", Cell::Str("opportunity".into())),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            imported.cells(&mut tx, "team_id").await.unwrap(),
            [Cell::Id(south), Cell::Id(north)]
        );
        assert_eq!(
            imported
                .cells(&mut tx, "salesperson_member_id")
                .await
                .unwrap(),
            [Cell::Id(membership), Cell::Null]
        );
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_submitted_lead_finds_its_customer_and_its_campaign_source() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let seller = user(&mut setup, "crm.phone", "group_sale_salesman").await;
        team(&mut setup, "Phones", seller).await;
        let indonesia = xmlid(&mut setup, "base", "id").await;
        let own = xmlid(&mut setup, "base", "main_partner").await;
        setup
            .env()
            .with_company(w.company)
            .unwrap()
            .records("res.partner")
            .unwrap()
            .browse([own])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_cell("country_id", Cell::Id(indonesia)),
            )
            .await
            .unwrap();
        let mut customers = Vec::new();
        for (name, phone) in [
            ("Toko Makmur", "+62 812-3456-7890"),
            ("Toko Sentosa", "0813 1111 2222"),
        ] {
            customers.push(
                partner(
                    &mut setup,
                    RawVals::new()
                        .set_cell("name", Cell::Str(name.into()))
                        .set_cell("phone", Cell::Str(phone.into())),
                )
                .await,
            );
        }
        let exhibition = setup
            .env()
            .records("utm.source")
            .unwrap()
            .create(
                &mut setup,
                vec![RawVals::new().set_cell("name", Cell::Str("Exhibition Jakarta".into()))],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm
            .begin_with(
                erp_orm::UserId::new(seller).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let env = tx.env();
        for (name, phone, source, customer, known) in [
            (
                "Written locally",
                "0812 3456 7890",
                " exhibition jakarta",
                customers[0],
                Some(exhibition),
            ),
            (
                "Written internationally",
                "+62 813-1111-2222",
                "Exhibition%",
                customers[1],
                None,
            ),
        ] {
            let wizard = env
                .records("crm.submit.wizard")
                .unwrap()
                .create(
                    &mut tx,
                    vec![
                        RawVals::new()
                            .set_cell("name", Cell::Str(name.into()))
                            .set_cell("company_name", Cell::Str("Toko".into()))
                            .set_cell("phone", Cell::Str(phone.into()))
                            .set_cell("source", Cell::Str(source.into())),
                    ],
                )
                .await
                .unwrap();
            let _: Value = wizard.call(&mut tx, "action_submit", ()).await.unwrap();
            let lead = env
                .records("crm.lead")
                .unwrap()
                .search(&mut tx, &erp_sdk::Domain::field("name").unwrap().eq(name))
                .await
                .unwrap();
            assert_eq!(many2one(&mut tx, &lead, "source_id").await, known);
            assert_eq!(text(&mut tx, &lead, "source").await.trim(), source.trim());
            let action: Value = lead.call(&mut tx, "action_qualify", ()).await.unwrap();
            let wizard = env
                .records("crm.qualify.wizard")
                .unwrap()
                .browse([action_record(&action)])
                .unwrap();
            assert_eq!(text(&mut tx, &wizard, "choice").await, "existing");
            assert_eq!(
                many2one(&mut tx, &wizard, "partner_id").await,
                Some(customer)
            );
        }
        tx.rollback().await.unwrap();
    });
}

/// Qualify `lead` with the proposed choice: its customer and the person in its contact roles.
async fn qualify(tx: &mut Transaction, lead: &Records) -> (Records, Records) {
    let action: Value = lead.call(tx, "action_qualify", ()).await.unwrap();
    let wizard = lead
        .env()
        .records("crm.qualify.wizard")
        .unwrap()
        .browse([action_record(&action)])
        .unwrap();
    let _: Value = wizard.call(tx, "action_convert", ()).await.unwrap();
    let customer = lead.related(tx, "partner_id").await.unwrap();
    let roles = lead.related(tx, "contact_role_ids").await.unwrap();
    (customer, roles.related(tx, "partner_id").await.unwrap())
}

async fn holds(tx: &mut Transaction, record: &Records, expected: &[(&str, Cell)]) {
    for (field, value) in expected {
        assert_eq!(record.cell(tx, field).await.unwrap(), *value, "{field}");
    }
}

/// Runs as a salesperson, who may create contacts but not change them.
#[test]
fn qualify_carries_the_address_and_personal_details_of_a_lead_to_new_contacts_only() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let seller = user(&mut setup, "crm.details", "group_sale_salesman").await;
        team(&mut setup, "Details", seller).await;
        let country = Cell::Id(xmlid(&mut setup, "base", "id").await);
        let jakarta = Cell::Id(xmlid(&mut setup, "base", "state_id_jk").await);
        let own = xmlid(&mut setup, "base", "main_partner").await;
        setup
            .env()
            .with_company(w.company)
            .unwrap()
            .records("res.partner")
            .unwrap()
            .browse([own])
            .unwrap()
            .write(
                &mut setup,
                RawVals::new().set_cell("country_id", country.clone()),
            )
            .await
            .unwrap();
        let known = partner(
            &mut setup,
            RawVals::new()
                .set_cell("name", Cell::Str("Toko Lama".into()))
                .set_cell("phone", Cell::Str("0813 1111 2222".into()))
                .set_cell("city", Cell::Str("Bandung".into())),
        )
        .await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm
            .begin_with(
                erp_orm::UserId::new(seller).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let env = tx.env();
        let leads = env.records("crm.lead").unwrap();
        let str = |value: &str| Cell::Str(value.into());
        let address = [
            ("street", str("Jl. Sudirman 1")),
            ("street2", str("Lantai 3")),
            ("zip", str("10220")),
            ("city", str("Jakarta")),
            ("state_id", jakarta),
            ("country_id", country),
        ];
        let person = [("job_title", str("Buyer")), ("salutation", str("Mrs."))];
        let without_person = person.clone().map(|(field, _)| (field, Cell::Null));
        let enquiry = |mobile: &str, names: &[(&'static str, &str)]| {
            let mut vals = RawVals::new()
                .set_cell("name", str("Office equipment"))
                .set_cell("mobile", str(mobile))
                .set_cell("website", str("toko.example.test"));
            for (field, value) in address.iter().chain(&person) {
                vals = vals.set_cell(*field, value.clone());
            }
            for (field, value) in names {
                vals = vals.set_cell(*field, str(value));
            }
            vec![vals]
        };
        let website = ("website", str("http://toko.example.test"));

        let mobile = "+62 812-7000-0001";
        let lead = leads
            .create(&mut tx, enquiry(mobile, &[("contact_name", "Sari")]))
            .await
            .unwrap();
        assert_eq!(text(&mut tx, &lead, "priority").await, "0");
        let (sari, role) = qualify(&mut tx, &lead).await;
        assert!(role.is_empty());
        holds(&mut tx, &sari, &address).await;
        holds(&mut tx, &sari, &person).await;
        holds(&mut tx, &sari, &[website.clone(), ("mobile", str(mobile))]).await;

        // The company gets the address and website, the person the personal details.
        let mobile = "+62 812-7000-0002";
        let names = [("company_name", "Toko Baru"), ("contact_name", "Dewi")];
        let lead = leads
            .create(&mut tx, enquiry(mobile, &names))
            .await
            .unwrap();
        let (account, dewi) = qualify(&mut tx, &lead).await;
        holds(&mut tx, &account, &address).await;
        holds(&mut tx, &account, &without_person).await;
        holds(
            &mut tx,
            &account,
            &[website.clone(), ("mobile", Cell::Null)],
        )
        .await;
        holds(&mut tx, &dewi, &address).await;
        holds(&mut tx, &dewi, &person).await;
        holds(
            &mut tx,
            &dewi,
            &[
                ("mobile", str(mobile)),
                ("website", Cell::Null),
                ("type", str("contact")),
            ],
        )
        .await;

        // Without a person the company gets the mobile number; the rest stays on the lead.
        let mobile = "+62 812-7000-0003";
        let lead = leads
            .create(
                &mut tx,
                enquiry(mobile, &[("company_name", "Toko Sendiri")]),
            )
            .await
            .unwrap();
        let (account, role) = qualify(&mut tx, &lead).await;
        assert!(role.is_empty());
        holds(&mut tx, &account, &address).await;
        holds(&mut tx, &account, &without_person).await;
        holds(&mut tx, &account, &[website, ("mobile", str(mobile))]).await;
        holds(&mut tx, &lead, &person).await;

        // A mobile number finds the contact by its mobile or phone, in either spelling. The
        // contact keeps its own details and the lead what was entered on it.
        let lead = leads
            .create(
                &mut tx,
                enquiry("+62 813-1111-2222", &[("company_name", "Toko")]),
            )
            .await
            .unwrap();
        let (customer, _) = qualify(&mut tx, &lead).await;
        assert_eq!(customer.int().unwrap(), known);
        holds(
            &mut tx,
            &customer,
            &[
                ("phone", str("0813 1111 2222")),
                ("mobile", Cell::Null),
                ("city", str("Bandung")),
                ("street", Cell::Null),
                ("website", Cell::Null),
            ],
        )
        .await;
        holds(&mut tx, &customer, &without_person).await;
        holds(&mut tx, &lead, &address).await;
        for field in ["phone", "mobile"] {
            let lead = leads
                .create(
                    &mut tx,
                    vec![
                        RawVals::new()
                            .set_cell("name", str("Second enquiry"))
                            .set_cell(field, str("0812 7000 0001")),
                    ],
                )
                .await
                .unwrap();
            let (customer, _) = qualify(&mut tx, &lead).await;
            assert_eq!(customer.int().unwrap(), sari.int().unwrap(), "{field}");
        }
        tx.rollback().await.unwrap();
    });
}

#[test]
fn the_contact_form_asks_for_salutation_and_job_title_of_a_person_only() {
    use erp_sdk::expr::{EvalContext, ExprValue, eval_ast, wire::ValidatedAst};
    use erp_sdk::serde_json;
    run(async {
        let (db, installed) = cloned_sale().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        admin(&mut setup).await;
        let seller = user(&mut setup, "contact.form", "group_sale_salesman").await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm
            .begin(erp_orm::UserId::new(seller).unwrap())
            .await
            .unwrap();
        let env = tx.env();
        let form = vec![Value::list([Value::False, Value::str("form")])];
        let form = erp_addon_web::metadata_test_support::test_get_views(
            &env,
            &mut tx,
            "res.partner",
            form,
            32 << 20,
        )
        .await
        .unwrap();
        let form = serde_json::to_value(form).unwrap();
        let nodes = form["views"][0]["nodes"].as_array().unwrap();
        for name in ["salutation", "job_title"] {
            let field = nodes
                .iter()
                .find(|node| node["field"]["name"] == name)
                .unwrap();
            let hidden = serde_json::to_vec(&field["modifiers"]["invisible"]).unwrap();
            let hidden = ValidatedAst::from_json(&hidden).expect("an invisible expression");
            for company in [true, false] {
                let record =
                    EvalContext::standard().with_var("is_company", ExprValue::Bool(company));
                let hidden = eval_ast(hidden.as_expr(), &record).unwrap().is_truthy();
                assert_eq!(hidden, company, "{name}");
            }
        }
        tx.rollback().await.unwrap();
    });
}

#[test]
fn the_text_of_an_enquiry_stays_in_the_internal_notes_and_off_the_quotation() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let seller = user(&mut setup, "crm.notes", "group_sale_salesman").await;
        team(&mut setup, "Enquiries", seller).await;
        let dialog = xmlid(&mut setup, "crm", "submit_lead_form").await;
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm
            .begin_with(
                erp_orm::UserId::new(seller).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let env = tx.env();
        let form = erp_addon_web::metadata_test_support::test_form_readonly(
            &env,
            &mut tx,
            "crm.submit.wizard",
            Some(dialog),
            &[],
        )
        .await
        .unwrap();
        assert_eq!(form.get("description"), Some(&false));
        let wizard = env
            .records("crm.submit.wizard")
            .unwrap()
            .create(
                &mut tx,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Enquiry with a text".into()))
                        .set_cell("company_name", Cell::Str("Toko Makmur".into()))
                        .set_cell(
                            "description",
                            Cell::Str(
                                "<p>Needs <strong>20 units</strong></p><script>alert(1)</script>"
                                    .into(),
                            ),
                        ),
                ],
            )
            .await
            .unwrap();
        let _: Value = wizard.call(&mut tx, "action_submit", ()).await.unwrap();
        let lead = env
            .records("crm.lead")
            .unwrap()
            .search(
                &mut tx,
                &erp_sdk::Domain::field("name")
                    .unwrap()
                    .eq("Enquiry with a text"),
            )
            .await
            .unwrap();
        assert_eq!(lead.len(), 1);
        let notes = "<p>Needs <strong>20 units</strong></p>";
        assert_eq!(text(&mut tx, &lead, "description").await, notes);
        let action: Value = lead.call(&mut tx, "action_qualify", ()).await.unwrap();
        let _: Value = env
            .records("crm.qualify.wizard")
            .unwrap()
            .browse([action_record(&action)])
            .unwrap()
            .call(&mut tx, "action_convert", ())
            .await
            .unwrap();
        assert_eq!(text(&mut tx, &lead, "kind").await, "opportunity");
        assert_eq!(text(&mut tx, &lead, "description").await, notes);
        let action: Value = lead
            .call(&mut tx, "action_create_quotation", ())
            .await
            .unwrap();
        let quote = env
            .records("sale.order")
            .unwrap()
            .browse([action_record(&action)])
            .unwrap();
        let terms = quote.cell(&mut tx, "note").await.unwrap();
        assert!(!format!("{terms:?}").contains("20 units"), "{terms:?}");
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_sales_manager_deletes_wrong_leads_but_no_win_and_no_quoted_deal() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let manager = user(&mut setup, "crm.cleanup.manager", "group_sale_manager").await;
        let seller = user(&mut setup, "crm.cleanup.seller", "group_sale_salesman").await;
        let env = setup.env().with_company(w.company).unwrap();
        let mut records = Vec::new();
        for (name, kind) in [
            ("Duplicate enquiry", "lead"),
            ("Won deal", "opportunity"),
            ("Quoted deal", "opportunity"),
        ] {
            records.push(
                env.records("crm.lead")
                    .unwrap()
                    .create(
                        &mut setup,
                        vec![
                            RawVals::new()
                                .set_cell("name", Cell::Str(name.into()))
                                .set_cell("kind", Cell::Str(kind.into()))
                                .set_cell("user_id", Cell::Id(seller))
                                .set_cell("partner_id", Cell::Id(w.customer)),
                        ],
                    )
                    .await
                    .unwrap(),
            );
        }
        let _: () = records[1]
            .call(&mut setup, "action_win", ("Signed".to_owned(),))
            .await
            .unwrap();
        let _: Value = records[2]
            .call(&mut setup, "action_create_quotation", ())
            .await
            .unwrap();
        let [wrong, won, quoted] = [0, 1, 2].map(|i: usize| records[i].int().unwrap());
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let context = Context::new().with_company_id(w.company);
        let delete = async |tx: &mut Transaction, ids: Vec<i64>| {
            let leads = tx.env().records("crm.lead").unwrap().browse(ids).unwrap();
            tx.savepoint(async move |tx| {
                leads.unlink(tx).await?;
                tx.flush().await
            })
            .await
        };
        let mut tx = orm
            .begin_with(erp_orm::UserId::new(seller).unwrap(), context.clone())
            .await
            .unwrap();
        assert_eq!(
            delete(&mut tx, vec![wrong])
                .await
                .unwrap_err()
                .kind()
                .http_status(),
            403
        );
        tx.rollback().await.unwrap();
        drop(tx);

        // The notification that comes with the assignment is deleted under a recorded operation.
        let mut tx = erp_testkit::begin_audited_fixture_with(
            &orm,
            erp_orm::BeginOptions::new(erp_orm::UserId::new(manager).unwrap()).context(context),
        )
        .await
        .unwrap();
        let leads = tx.env().records("crm.lead").unwrap();
        // What Sales Conversion counts as received.
        let received = erp_sdk::Domain::field("originated_as_lead")
            .unwrap()
            .eq(true);
        let before = leads.search_count(&mut tx, &received, None).await.unwrap();
        refused(
            delete(&mut tx, vec![wrong, won]).await,
            ErrorKind::UserError,
            "Reopen it before deleting it",
        );
        refused(
            delete(&mut tx, vec![quoted]).await,
            ErrorKind::UserError,
            "has quotations or orders",
        );
        delete(&mut tx, vec![wrong]).await.unwrap();
        assert_eq!(
            leads.search_count(&mut tx, &received, None).await.unwrap(),
            before - 1
        );
        let visits: i64 = tx
            .query(
                "SELECT count(*)::int8 FROM crm_stage_history WHERE lead_id = $1",
                &[&wrong],
            )
            .await
            .unwrap()[0]
            .get(0);
        assert_eq!(visits, 0);
        let mistaken = leads.browse([won]).unwrap();
        let _: () = mistaken.call(&mut tx, "action_reopen", ()).await.unwrap();
        delete(&mut tx, vec![won]).await.unwrap();
        tx.commit().await.unwrap();
    });
}

/// A CRM database with a manager and a salesperson, and open deals of the salesperson.
async fn deals_to_lose(names: &[&str]) -> (TestDb, Orm, i64, [i64; 2], Vec<i64>) {
    let (db, installed) = install_crm().await;
    let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
        .await
        .unwrap();
    let w = world(&mut setup).await;
    admin(&mut setup).await;
    let manager = user(&mut setup, "crm.loss.manager", "group_sale_manager").await;
    let seller = user(&mut setup, "crm.loss.seller", "group_sale_salesman").await;
    team(&mut setup, "Losses", seller).await;
    let deals = names
        .iter()
        .map(|name| {
            RawVals::new()
                .set_cell("name", Cell::Str((*name).into()))
                .set_cell("kind", Cell::Str("opportunity".into()))
                .set_cell("user_id", Cell::Id(seller))
                .set_cell("partner_id", Cell::Id(w.customer))
        })
        .collect();
    let deals = setup
        .env()
        .with_company(w.company)
        .unwrap()
        .records("crm.lead")
        .unwrap()
        .create(&mut setup, deals)
        .await
        .unwrap()
        .ids();
    setup.commit().await.unwrap();
    drop(setup);
    let orm = policy_orm(&db, &installed).await;
    (db, orm, w.company, [manager, seller], deals)
}

/// Mark Lost as the form does it: open the dialog, save the choice, confirm.
async fn lose_in_dialog(
    tx: &mut Transaction,
    deal: &Records,
    reason: Option<i64>,
    note: &str,
) -> erp_fields::Result<Records> {
    let action: Value = deal.call(tx, "action_open_lose_wizard", ()).await?;
    let env = deal.env().clone();
    let shown =
        erp_addon_web::metadata_test_support::test_normalize_action_result(&env, tx, action)
            .await?;
    let shown = erp_sdk::serde_json::to_value(&shown).unwrap().to_string();
    assert!(shown.contains("crm.lose.wizard"), "{shown}");
    let mut values = RawVals::new().set_cell("note", Cell::Str(note.into()));
    if let Some(reason) = reason {
        values.insert("lost_reason_id".into(), Cell::Id(reason));
    }
    let wizards = env
        .records("crm.lose.wizard")?
        .with_context([("default_lead_id", Value::Int(deal.int()?))]);
    tx.savepoint(async move |tx| {
        let wizard = wizards.create(tx, vec![values]).await?;
        tx.flush().await?;
        let _: () = wizard.call(tx, "action_confirm", ()).await?;
        Ok(wizard)
    })
    .await
}

#[test]
fn lost_deals_are_grouped_by_the_reason_chosen_in_the_dialog() {
    use erp_addon_web::metadata_test_support::test_get_views;
    use erp_sdk::serde_json::json;
    run(async {
        let (_db, orm, company, [_, seller], ids) =
            deals_to_lose(&["Fleet", "Printers", "Desks"]).await;
        let mut tx = orm
            .begin_with(
                erp_orm::UserId::new(seller).unwrap(),
                Context::new().with_company_id(company),
            )
            .await
            .unwrap();
        let price = xmlid(&mut tx, "crm", "loss_price").await;
        let silent = xmlid(&mut tx, "crm", "loss_no_response").await;
        let leads = tx.env().records("crm.lead").unwrap();
        let deals: Vec<Records> = ids.iter().map(|id| leads.browse([*id]).unwrap()).collect();

        let unchosen = lose_in_dialog(&mut tx, &deals[0], None, "").await;
        assert!(unchosen.is_err(), "the reason is required");
        assert_eq!(text(&mut tx, &deals[0], "state").await, "open");

        let wizard = lose_in_dialog(
            &mut tx,
            &deals[0],
            Some(price),
            " 10% above the other offer ",
        )
        .await
        .unwrap();
        let again: erp_fields::Result<Value> =
            deals[0].call(&mut tx, "action_open_lose_wizard", ()).await;
        refused(
            again.map(drop),
            ErrorKind::UserError,
            "Only an open lead or opportunity",
        );
        lose_in_dialog(&mut tx, &deals[1], Some(price), "  ")
            .await
            .unwrap();
        lose_in_dialog(&mut tx, &deals[2], Some(silent), "")
            .await
            .unwrap();
        for (deal, reason, readable) in [
            (&deals[0], price, "Price: 10% above the other offer"),
            (&deals[1], price, "Price"),
            (&deals[2], silent, "No response"),
        ] {
            assert_eq!(text(&mut tx, deal, "state").await, "lost");
            assert_eq!(
                many2one(&mut tx, deal, "lost_reason_id").await,
                Some(reason)
            );
            assert_eq!(text(&mut tx, deal, "close_reason").await, readable);
        }

        let lost = erp_sdk::Domain::field("state").unwrap().eq("lost");
        let groups = leads
            .web_read_group(
                &mut tx,
                erp_orm::WebReadGroup::new(lost, ["lost_reason_id"]),
            )
            .await
            .unwrap();
        let groups = erp_fields::convert::value_to_json(&groups).unwrap();
        let counts: Vec<_> = groups["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|group| (group["lost_reason_id"].clone(), group["__count"].clone()))
            .collect();
        assert_eq!(
            counts,
            [
                (json!([price, "Price"]), json!(2)),
                (json!([silent, "No response"]), json!(1)),
            ]
        );
        let env = tx.env();
        let views = ["search", "form", "list", "pivot", "graph"]
            .map(|kind| Value::list([Value::False, Value::str(kind)]));
        let shown = test_get_views(&env, &mut tx, "crm.lead", views.to_vec(), 32 << 20)
            .await
            .unwrap();
        let search = json!(shown.views[0].nodes);
        let search = search.as_array().unwrap();
        assert!(search.iter().any(
            |node| node["kind"] == "search_field" && node["field"]["name"] == "lost_reason_id"
        ));
        assert!(search.iter().any(|node| node["name"] == "by_loss_reason"
            && node["context"]["nodes"][1]["value"]["value"] == "lost_reason_id"));

        // A repeated confirm is the same decision. Another reason is a new one.
        let _: () = wizard.call(&mut tx, "action_confirm", ()).await.unwrap();
        assert_eq!(
            text(&mut tx, &deals[0], "close_reason").await,
            "Price: 10% above the other offer"
        );
        let other = deals[0].clone();
        refused(
            tx.savepoint(async move |tx| {
                other
                    .call(tx, "action_lose", (silent, None::<String>))
                    .await
            })
            .await,
            ErrorKind::UserError,
            "Reopen the deal",
        );
        let _: () = deals[0].call(&mut tx, "action_reopen", ()).await.unwrap();
        holds(
            &mut tx,
            &deals[0],
            &[
                ("state", Cell::Str("open".into())),
                ("lost_reason_id", Cell::Null),
                ("close_reason", Cell::Null),
            ],
        )
        .await;
        // The loss stays readable in the stage history.
        let visits = deals[0].related(&mut tx, "history_ids").await.unwrap();
        assert!(
            visits
                .cells(&mut tx, "closing_reason")
                .await
                .unwrap()
                .contains(&Cell::Str("Price: 10% above the other offer".into()))
        );
        tx.rollback().await.unwrap();
    });
}

/// What an integration sends to the lose action over JSON-2.
async fn lose_by_rpc(
    tx: &mut Transaction,
    deal: &Records,
    args: &[(&str, Value)],
) -> Result<(), String> {
    use erp_orm::rpc::{Exposure, RpcArgs};
    let exposure = tx.exposure().get(deal.model_id(), "action_lose").cloned();
    let Some(Exposure::Exposed(lose)) = exposure else {
        panic!("action_lose is exposed")
    };
    let args = args.iter().map(|(k, v)| ((*k).to_owned(), v.clone()));
    let args = RpcArgs::new(args.collect());
    let deal = deal.clone();
    let mut answer = Ok(());
    let kept = tx
        .savepoint(async |tx| {
            lose.call(tx, deal, args).await.map(drop).map_err(|error| {
                answer = Err(error.to_string());
                erp_fields::Error::user("refused")
            })
        })
        .await;
    assert_eq!(kept.is_ok(), answer.is_ok());
    answer
}

#[test]
fn an_integration_marks_a_deal_lost_only_with_an_active_reason_of_the_list() {
    run(async {
        let (_db, orm, company, [manager, seller], ids) = deals_to_lose(&["Fleet"]).await;
        let context = Context::new().with_company_id(company);
        let mut tx = orm
            .begin_with(erp_orm::UserId::new(manager).unwrap(), context.clone())
            .await
            .unwrap();
        let price = xmlid(&mut tx, "crm", "loss_price").await;
        let archived = xmlid(&mut tx, "crm", "loss_postponed").await;
        tx.env()
            .records("crm.loss.reason")
            .unwrap()
            .browse([archived])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = orm
            .begin_with(erp_orm::UserId::new(seller).unwrap(), context)
            .await
            .unwrap();
        let deal = tx
            .env()
            .records("crm.lead")
            .unwrap()
            .browse([ids[0]])
            .unwrap();
        for (args, message) in [
            (vec![], "missing a required argument: 'lost_reason_id'"),
            (
                vec![("lost_reason_id", Value::str("No answer"))],
                "argument 'lost_reason_id': expected an integer",
            ),
            (
                vec![("lost_reason_id", Value::Int(987_654_321))],
                "does not exist",
            ),
            (vec![("lost_reason_id", Value::Int(archived))], "archived"),
            (
                vec![
                    ("lost_reason_id", Value::Int(price)),
                    ("note", Value::str("a".repeat(501))),
                ],
                "500 characters",
            ),
        ] {
            let error = lose_by_rpc(&mut tx, &deal, &args).await.unwrap_err();
            assert!(error.contains(message), "expected {message:?} in {error:?}");
        }
        refused(
            write(
                &mut tx,
                &deal,
                RawVals::new().set_cell("lost_reason_id", Cell::Id(price)),
            )
            .await,
            ErrorKind::Validation,
            "lifecycle actions",
        );
        assert_eq!(text(&mut tx, &deal, "state").await, "open");
        assert_eq!(many2one(&mut tx, &deal, "lost_reason_id").await, None);

        lose_by_rpc(
            &mut tx,
            &deal,
            &[
                ("lost_reason_id", Value::Int(price)),
                ("note", Value::str("Chose a used machine")),
            ],
        )
        .await
        .unwrap();
        assert_eq!(text(&mut tx, &deal, "state").await, "lost");
        // The retry of a call that succeeded stays a success when the reason is archived meanwhile.
        let reasons = tx.env().records("crm.loss.reason").unwrap().sudo(true);
        reasons
            .browse([price])
            .unwrap()
            .write(
                &mut tx,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await
            .unwrap();
        lose_by_rpc(&mut tx, &deal, &[("lost_reason_id", Value::Int(price))])
            .await
            .unwrap();
        assert_eq!(
            text(&mut tx, &deal, "close_reason").await,
            "Price: Chose a used machine"
        );
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_sales_manager_maintains_the_loss_reasons_that_salespeople_only_choose() {
    run(async {
        let (_db, orm, company, [manager, seller], _) = deals_to_lose(&[]).await;
        let context = Context::new().with_company_id(company);
        let named = |name: &str| vec![RawVals::new().set_cell("name", Cell::Str(name.into()))];
        let add = async |tx: &mut Transaction, vals: Vec<RawVals>| {
            let reasons = tx.env().records("crm.loss.reason").unwrap();
            tx.savepoint(async move |tx| {
                let reason = reasons.create(tx, vals).await?;
                tx.flush().await?;
                Ok(reason)
            })
            .await
        };
        let mut tx = orm
            .begin_with(erp_orm::UserId::new(manager).unwrap(), context.clone())
            .await
            .unwrap();
        let shipped = tx
            .env()
            .records("crm.loss.reason")
            .unwrap()
            .search(&mut tx, &erp_sdk::Domain::TRUE)
            .await
            .unwrap();
        assert_eq!(
            shipped.cells(&mut tx, "name").await.unwrap(),
            [
                "Price",
                "Competitor chosen",
                "No budget",
                "No response",
                "Requirements not met",
                "Postponed",
            ]
            .map(|name| Cell::Str(name.into()))
        );
        let reason = add(&mut tx, named("Tender cancelled")).await.unwrap();
        write(
            &mut tx,
            &reason,
            RawVals::new().set_cell("name", Cell::Str("Tender withdrawn".into())),
        )
        .await
        .unwrap();
        // Other spellings of one reason would split the report again.
        for (name, message) in [
            ("  PRICE ", "already exists"),
            ("  ", "Enter a reason name"),
        ] {
            let error = add(&mut tx, named(name)).await.unwrap_err();
            assert!(error.message().contains(message), "{name:?}: {error:?}");
        }
        // The next upgrade would bring a deleted starter reason back.
        let unwanted = shipped.clone();
        let deleted = tx
            .savepoint(async move |tx| unwanted.unlink(tx).await)
            .await;
        refused(deleted, ErrorKind::Access, "");
        write(
            &mut tx,
            &reason,
            RawVals::new().set_cell("active", Cell::Bool(false)),
        )
        .await
        .unwrap();
        let env = tx.env();
        for (model, kinds) in [
            ("crm.loss.reason", &["list", "form", "search"][..]),
            ("crm.lose.wizard", &["form"]),
        ] {
            let views = kinds
                .iter()
                .map(|kind| Value::list([Value::False, Value::str(*kind)]))
                .collect();
            erp_addon_web::metadata_test_support::test_get_views(
                &env,
                &mut tx,
                model,
                views,
                32 << 20,
            )
            .await
            .unwrap();
        }
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = orm
            .begin_with(erp_orm::UserId::new(seller).unwrap(), context)
            .await
            .unwrap();
        let error = add(&mut tx, named("My own reason")).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::Access);
        let shipped = shipped.with_env(tx.env());
        refused(
            write(
                &mut tx,
                &shipped,
                RawVals::new().set_cell("active", Cell::Bool(false)),
            )
            .await,
            ErrorKind::Access,
            "",
        );
        tx.rollback().await.unwrap();
    });
}

/// The users who follow `lead`, and who was personally notified of it, in order.
async fn followed_and_notified(tx: &mut Transaction, lead: &Records) -> (Vec<i64>, Vec<i64>) {
    tx.flush().await.unwrap();
    let id = lead.int().unwrap();
    let mut users = Vec::new();
    for sql in [
        "SELECT u.id::int8 FROM mail_followers f JOIN res_users u ON u.partner_id = f.partner_id
         WHERE f.res_model = 'crm.lead' AND f.res_id = $1 ORDER BY 1",
        "SELECT u.id::int8 FROM mail_message m
         JOIN mail_message_notified_rel r ON r.message_id = m.id
         JOIN res_users u ON u.partner_id = r.partner_id
         WHERE m.model = 'crm.lead' AND m.res_id = $1 ORDER BY m.id, 1",
    ] {
        let rows = tx.query(sql, &[&id]).await.unwrap();
        users.push(rows.iter().map(|row| row.get(0)).collect());
    }
    let notified = users.pop().unwrap();
    (users.pop().unwrap(), notified)
}

#[test]
fn a_new_salesperson_follows_the_lead_and_is_notified_in_place_of_the_former_one() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let manager = user(&mut setup, "assign.manager", "group_sale_manager").await;
        let first = user(&mut setup, "assign.first", "group_sale_salesman").await;
        let second = user(&mut setup, "assign.second", "group_sale_salesman").await;
        let team_id = team(&mut setup, "Assignments", first).await;
        let env = setup.env().with_company(w.company).unwrap();
        let members = env.records("crm.team.member").unwrap();
        let second_member = members
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("crm_team_id", Cell::Id(team_id))
                        .set_cell("user_id", Cell::Id(second)),
                ],
            )
            .await
            .unwrap()
            .int()
            .unwrap();
        let of_first = erp_sdk::Domain::field("user_id").unwrap().eq(first);
        let first_member = members
            .search(&mut setup, &of_first)
            .await
            .unwrap()
            .int()
            .unwrap();
        let queue = ["Assigned", "Claimed", "Kept", "Won", "Ordered"]
            .into_iter()
            .map(|name| {
                RawVals::new()
                    .set_cell("name", Cell::Str(name.into()))
                    .set_cell("kind", Cell::Str("opportunity".into()))
                    .set_cell("partner_id", Cell::Id(w.customer))
                    .set_cell("user_id", Cell::Null)
                    .set_cell("team_id", Cell::Id(team_id))
            })
            .collect();
        let queue = env
            .records("crm.lead")
            .unwrap()
            .create(&mut setup, queue)
            .await
            .unwrap()
            .ids();
        // A data file assigns without telling anybody, also when an upgrade changes its value.
        let loader = env.with_context([("install_mode", Value::Bool(true))]);
        let loaded = RawVals::new()
            .set_cell("name", Cell::Str("From a data file".into()))
            .set_cell("user_id", Cell::Id(first));
        let loaded = loader
            .records("crm.lead")
            .unwrap()
            .create(&mut setup, vec![loaded])
            .await
            .unwrap();
        loaded
            .write(
                &mut setup,
                RawVals::new().set_cell("user_id", Cell::Id(second)),
            )
            .await
            .unwrap();
        assert_eq!(
            followed_and_notified(&mut setup, &loaded).await,
            (vec![], vec![])
        );
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let context = Context::new().with_company_id(w.company);

        let mut tx = orm
            .begin_with(erp_orm::UserId::new(first).unwrap(), context.clone())
            .await
            .unwrap();
        let claimed = tx.env().records("crm.lead").unwrap();
        let claimed = claimed.browse([queue[1]]).unwrap();
        let _: () = claimed.call(&mut tx, "action_claim", ()).await.unwrap();
        assert_eq!(
            followed_and_notified(&mut tx, &claimed).await,
            (vec![first], vec![]),
            "nobody is told about their own claim"
        );
        tx.commit().await.unwrap();
        drop(tx);

        let mut tx = orm
            .begin_with(erp_orm::UserId::new(manager).unwrap(), context)
            .await
            .unwrap();
        let leads = tx.env().records("crm.lead").unwrap();
        let [assigned, _, kept, won, ordered] =
            [0, 1, 2, 3, 4].map(|index| leads.browse([queue[index]]).unwrap());
        let member = |id| RawVals::new().set_cell("salesperson_member_id", Cell::Id(id));
        // Saving the same choice again is no new assignment.
        for _ in 0..2 {
            assigned.write(&mut tx, member(first_member)).await.unwrap();
            assert_eq!(
                followed_and_notified(&mut tx, &assigned).await,
                (vec![first], vec![first])
            );
        }
        let rows = tx
            .query(
                "SELECT m.message_type::text, m.subject::text, u.id::int8 FROM mail_message m
                 JOIN res_users u ON u.partner_id = m.author_id
                 WHERE m.model = 'crm.lead' AND m.res_id = $1",
                &[&queue[0]],
            )
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get::<_, String>(0), "user_notification");
        assert_eq!(rows[0].get::<_, String>(1), "Assigned to you: Assigned");
        assert_eq!(rows[0].get::<_, i64>(2), manager);
        // The former salesperson may no longer open the lead, so its comments stop reaching them.
        assigned
            .write(&mut tx, member(second_member))
            .await
            .unwrap();
        assert_eq!(
            followed_and_notified(&mut tx, &assigned).await,
            (vec![second], vec![first, second])
        );
        // The lead of someone who left the company.
        tx.execute(
            "UPDATE res_users SET active = false WHERE id = $1",
            &[&second],
        )
        .await
        .unwrap();
        tx.invalidate_all().await.unwrap();
        assigned.write(&mut tx, member(first_member)).await.unwrap();
        assert_eq!(
            followed_and_notified(&mut tx, &assigned).await,
            (vec![first], vec![first, second, first])
        );
        // A lead that goes back to the queue loses its salesperson as a follower.
        let released = RawVals::new().set_cell("user_id", Cell::Null);
        assigned.write(&mut tx, released).await.unwrap();
        assert_eq!(
            followed_and_notified(&mut tx, &assigned).await,
            (vec![], vec![first, second, first])
        );
        // One call for several leads tells about each of them. Such a write counts its own leads, as
        // a create does, whatever number the context of the caller holds.
        let to = |user| RawVals::new().set_cell("user_id", Cell::Id(user));
        leads
            .browse([queue[0], queue[2]])
            .unwrap()
            .with_context([("mail_assigned_count", Value::Int(4097))])
            .write(&mut tx, to(first))
            .await
            .unwrap();
        assert_eq!(
            followed_and_notified(&mut tx, &assigned).await,
            (vec![first], vec![first, second, first, first])
        );
        assert_eq!(
            followed_and_notified(&mut tx, &kept).await,
            (vec![first], vec![first])
        );
        // Whoever may read every lead keeps following it.
        kept.write(&mut tx, to(manager)).await.unwrap();
        kept.write(&mut tx, to(first)).await.unwrap();
        assert_eq!(
            followed_and_notified(&mut tx, &kept).await,
            (
                vec![manager.min(first), manager.max(first)],
                vec![first, first]
            )
        );
        // The credit of a win moves like any other assignment.
        won.write(&mut tx, to(manager)).await.unwrap();
        let _: () = won
            .call(&mut tx, "action_win", ("Signed".to_owned(),))
            .await
            .unwrap();
        won.write(&mut tx, to(first)).await.unwrap();
        assert_eq!(followed_and_notified(&mut tx, &won).await.1, vec![first]);
        // An order gives a deal without a salesperson its own.
        let _: () = ordered
            .call(
                &mut tx,
                "_win_from_order",
                ("S00001".to_owned(), Some(first)),
            )
            .await
            .unwrap();
        assert_eq!(
            followed_and_notified(&mut tx, &ordered).await,
            (vec![first], vec![first])
        );
        tx.rollback().await.unwrap();
    });
}

#[test]
fn a_new_lead_tells_the_salesperson_it_is_routed_to_but_an_import_does_not() {
    run(async {
        let (db, installed) = install_crm().await;
        let mut setup = erp_testkit::begin_audited_fixture(&installed, SUPERUSER_ID)
            .await
            .unwrap();
        let w = world(&mut setup).await;
        admin(&mut setup).await;
        let submitter = user(&mut setup, "route.submitter", "group_sale_salesman").await;
        let seller = user(&mut setup, "route.seller", "group_sale_salesman").await;
        let team_id = team(&mut setup, "Web team", seller).await;
        setup
            .env()
            .with_company(w.company)
            .unwrap()
            .records("crm.rule")
            .unwrap()
            .create(
                &mut setup,
                vec![
                    RawVals::new()
                        .set_cell("name", Cell::Str("Web enquiries".into()))
                        .set_cell("source", Cell::Str("Web".into()))
                        .set_cell("team_id", Cell::Id(team_id))
                        .set_cell("company_id", Cell::Id(w.company)),
                ],
            )
            .await
            .unwrap();
        setup.commit().await.unwrap();
        drop(setup);
        let orm = policy_orm(&db, &installed).await;
        let mut tx = orm
            .begin_with(
                erp_orm::UserId::new(submitter).unwrap(),
                Context::new().with_company_id(w.company),
            )
            .await
            .unwrap();
        let leads = tx.env().records("crm.lead").unwrap();
        for (name, import, notified) in [
            ("Typed enquiry", false, vec![seller]),
            ("Imported enquiry", true, vec![]),
        ] {
            let lead = leads
                .with_context([
                    ("crm_personal_form", Value::Bool(false)),
                    ("default_name", Value::str(name)),
                    ("import_file", Value::Bool(import)),
                    // the call counts its own leads
                    ("mail_assigned_count", Value::Int(4097)),
                ])
                .create(
                    &mut tx,
                    vec![RawVals::new().set_cell("source", Cell::Str("Web".into()))],
                )
                .await
                .unwrap();
            assert_eq!(
                followed_and_notified(&mut tx, &lead).await,
                (vec![seller], notified),
                "{name}"
            );
        }
        tx.rollback().await.unwrap();
    });
}

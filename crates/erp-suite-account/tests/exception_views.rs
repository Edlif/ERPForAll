// SPDX-License-Identifier: MIT OR Apache-2.0
//! The screens of Accounting Exceptions: who finds which menu, what each one opens, and what the
//! form of an exception offers for its type and state.
#![recursion_limit = "256"]
#![allow(clippy::unwrap_used, clippy::panic, reason = "tests")]

#[allow(dead_code, reason = "shared fixture of the exception suites")]
mod exception_fixture;
#[allow(dead_code, reason = "shared installation fixture")]
mod installed;
#[path = "../../../testdata/native_view_layouts.rs"]
#[allow(dead_code, reason = "shared fixture also supports complete XML files")]
mod native_view_layouts;
use erp_addon_web::metadata_test_support::{
    test_get_views, test_load_action_views, test_load_menus,
};
use erp_sdk::SUPERUSER_ID;
use erp_sdk::expr::{EvalContext, ExprValue, eval_ast, wire::ValidatedAst};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, to_value, to_vec};
use exception_fixture::{
    CONFIG, Shop, answer, begin, exceptions, finding, install, leg, one, person, shop,
};
use installed::{big_stack, policy_orm, user, xml_id};

const BYTES: usize = 32 * 1024 * 1024;

/// The menus and the action behind each, in the order of the application menu.
const MENUS: [(&str, &str); 4] = [
    ("menu_exception_review", "action_exception_review"),
    ("menu_exception_overview", "action_exception_overview"),
    ("menu_exception_all", "action_exception_all"),
    ("menu_exception_detection", "action_exception_detection"),
];

#[test]
fn every_screen_renders() -> Result<(), Box<dyn std::error::Error>> {
    let registry = erp_sdk::RegistryBuilder::new([
        &erp_addon_base::ADDON,
        &erp_addon_web::ADDON,
        &erp_addon_uom::ADDON,
        &erp_addon_product::ADDON,
        &erp_addon_analytic::ADDON,
        &erp_addon_account::ADDON,
        &erp_addon_account_exceptions::ADDON,
    ])
    .require_sql_objects([&erp_addon_account::reconcile::history_guard::MANIFEST])
    .build()?;
    native_view_layouts::check(
        registry,
        &[
            (
                "account",
                "security/account_security.xml",
                include_str!("../../../addons/account/security/account_security.xml"),
            ),
            (
                "account_exceptions",
                "views/exceptions.xml",
                include_str!("../../../addons/account_exceptions/views/exceptions.xml"),
            ),
        ],
        8,
    )
}

/// Opens the action of a menu, with its views, as the user of `tx`.
async fn open(tx: &mut Transaction, action: &str) -> Json {
    let action = xml_id(tx, "account_exceptions", action).await;
    let screen = test_load_action_views(&tx.env(), tx, action, BYTES).await;
    to_value(screen.unwrap()).unwrap()
}

fn nodes<'a>(screen: &'a Json, kind: &str) -> &'a Vec<Json> {
    screen["views"]["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|view| view["nodes"][0]["kind"] == kind)
        .unwrap_or_else(|| panic!("no {kind}: {screen}"))["nodes"]
        .as_array()
        .unwrap()
}

/// The buttons and the fields the form shows for an exception of this type in this state.
fn shown(screen: &Json, kind: &str, state: &str) -> (Vec<String>, Vec<String>) {
    let (mut buttons, mut fields) = (Vec::new(), Vec::new());
    let form = nodes(screen, "form");
    let mut values = EvalContext::standard();
    for node in form.iter().filter(|node| node["kind"] == "field") {
        // everything else on the form has a value
        let name = node["field"]["name"].as_str().unwrap();
        values.set(name, ExprValue::Int(1));
    }
    values.set("kind", ExprValue::from(kind));
    values.set("state", ExprValue::from(state));
    for node in form {
        let (list, name) = match node["kind"].as_str().unwrap() {
            "button" => (&mut buttons, &node["name"]),
            "field" => (&mut fields, &node["field"]["name"]),
            _ => continue,
        };
        let hidden = &node["modifiers"]["invisible"];
        if !hidden.is_null() {
            let hidden = ValidatedAst::from_json(&to_vec(hidden).unwrap()).unwrap();
            if eval_ast(hidden.as_expr(), &values).unwrap().is_truthy() {
                continue;
            }
        }
        list.push(name.as_str().unwrap().to_owned());
    }
    (buttons, fields)
}

async fn accrual(tx: &mut Transaction, s: &Shop) -> i64 {
    let legs = vec![leg(s.expense, None, "100"), leg(s.accrued, None, "-100")];
    one(tx, s, "entry", None, legs).await
}

#[test]
fn accounting_users_review_managers_set_up_and_readers_only_read() {
    big_stack(menus_body);
}

async fn menus_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let reader = person(&mut tx, s.company, "group_account_readonly", "reader").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let manager = person(&mut tx, s.company, "group_account_manager", "manager").await;
    let internal = xml_id(&mut tx, "base", "group_user").await;
    let employee = user(&mut tx, s.company, internal, "employee").await;
    let entry = accrual(&mut tx, &s).await;
    finding(&mut tx, s.company, entry, &[]).await;
    tx.commit().await.unwrap();
    let orm = policy_orm(&db, &orm).await;

    for (who, menus, reviews, sets_up) in [
        (employee, 0, false, false),
        (reader, 3, false, false),
        (accountant, 3, true, false),
        (manager, 4, true, true),
    ] {
        let mut tx = begin(&orm, who).await;
        let tree = test_load_menus(&tx.env(), &mut tx, BYTES).await.unwrap();
        let tree = to_value(tree).unwrap();
        for (at, (menu, action)) in MENUS.iter().enumerate() {
            let menu = xml_id(&mut tx, "account_exceptions", menu).await;
            let node = tree["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| node["id"] == menu);
            assert_eq!(node.is_some(), at < menus, "{action}: {tree}");
            let Some(node) = node else { continue };
            let id = xml_id(&mut tx, "account_exceptions", action).await;
            assert_eq!(node["action_id"], id);
            assert!(
                node["icon"].as_str().unwrap().starts_with("lucide:"),
                "{node}"
            );

            let screen = open(&mut tx, action).await;
            let settings = screen["action"]["model"] == CONFIG;
            let types: Vec<&str> = screen["action"]["views"]
                .as_array()
                .unwrap()
                .iter()
                .map(|view| view["type"].as_str().unwrap())
                .collect();
            let first = match *action {
                "action_exception_overview" => "kanban",
                _ => "list",
            };
            assert_eq!(types, [first, "form"], "{action}");
            if first == "kanban" {
                // the title is no link to the company: a click on the card opens the settings
                let title = nodes(&screen, first)
                    .iter()
                    .find(|node| node["kind"] == "field")
                    .unwrap();
                assert_eq!(title["field"]["name"], "display_name");
            }
            let form = nodes(&screen, "form");
            assert_eq!(form[0]["edit"] != false, settings && sets_up, "{action}");
            assert_eq!(form[0]["create"] != false, settings && sets_up, "{action}");
            assert_eq!(form[0]["delete"], false, "{action}");
            let buttons = form.iter().filter(|node| node["kind"] == "button").count();
            let expected = match (reviews, settings) {
                (false, _) => 0,
                (true, true) => 1,
                (true, false) => 7,
            };
            assert_eq!(buttons, expected, "{action}");
        }
        tx.rollback().await.unwrap();
    }
}

#[test]
fn the_queue_holds_what_waits_for_a_review_and_the_other_list_everything() {
    big_stack(queue_body);
}

async fn queue_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let s = shop(&mut tx, "Contoh Retail").await;
    let accountant = person(&mut tx, s.company, "group_account_user", "accountant").await;
    let entry = accrual(&mut tx, &s).await;
    let mut ids = Vec::new();
    for (signature, kind, state, confidence) in [
        ("'a:1'", "'amount'", "'open'", "'high'"),
        ("'a:2'", "'amount'", "'corrected'", "'high'"),
        ("'d:1'", "'duplicate'", "'open'", "'low'"),
        ("'d:2'", "'duplicate'", "'closed'", "'low'"),
        ("'b:1'", "'bank'", "'open'", "'high'"),
        ("'b:2'", "'bank'", "'valid'", "'high'"),
    ] {
        let extra = [
            ("signature", signature),
            ("kind", kind),
            ("state", state),
            ("confidence", confidence),
        ];
        ids.push(finding(&mut tx, s.company, entry, &extra).await);
    }
    tx.commit().await.unwrap();
    let orm = policy_orm(&db, &orm).await;
    let mut tx = begin(&orm, accountant).await;

    for (action, domain) in [
        ("action_exception_review", Some("[('state', '=', 'open')]")),
        ("action_exception_all", None),
    ] {
        let id = xml_id(&mut tx, "account_exceptions", action).await;
        let stored: Option<String> = tx
            .query("SELECT domain FROM ir_act_window WHERE id = $1", &[&id])
            .await
            .unwrap()[0]
            .get(0);
        assert_eq!(stored.as_deref(), domain);

        // the counters are about the open ones in both lists
        let screen = open(&mut tx, action).await;
        let list = nodes(&screen, "list");
        let board = list
            .iter()
            .find(|node| node["kind"] == "dashboard")
            .unwrap();
        let view = xml_id(&mut tx, "account_exceptions", "exception_list").await;
        let revision = board["revision"].as_str().unwrap().to_owned();
        let Value::Json(answer) = exceptions(&tx, &[])
            .call(
                &mut tx,
                "erp_read_dashboard",
                (id, view, revision, String::new(), Domain::TRUE),
            )
            .await
            .unwrap()
        else {
            panic!("the counters of a list");
        };
        let counts: Vec<(&str, &str)> = answer["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|count| {
                (
                    count["name"].as_str().unwrap(),
                    count["value"].as_str().unwrap(),
                )
            })
            .collect();
        assert_eq!(counts, [("high", "2"), ("duplicate", "1"), ("bank", "1")]);

        // the first field is the one the search box searches
        let first = list.iter().find(|node| node["kind"] == "field").unwrap();
        assert_eq!(first["field"]["name"], "move_id");
        // both lists are searched in the same way
        let search = xml_id(&mut tx, "account_exceptions", "exception_search").await;
        assert_eq!(screen["action"]["search_view_id"], search);
    }

    let search = xml_id(&mut tx, "account_exceptions", "exception_search").await;
    let search = vec![Value::list([Value::Int(search), Value::str("search")])];
    let search = test_get_views(&tx.env(), &mut tx, "account.exception", search, BYTES).await;
    let search = to_value(search.unwrap()).unwrap();
    let filters: Vec<&str> = search["views"][0]["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|node| node["kind"] == "search_filter")
        .map(|node| node["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        filters,
        [
            "To review",
            "Corrected",
            "No action needed",
            "Closed automatically",
            "With note",
            "Document",
            "Type",
            "Partner",
            "Period",
            "Journal",
            "Company",
            "Confidence",
            "Reviewed by",
        ]
    );

    // the history of an exception, the latest step first
    for note in ["Asked the buyer.", "Paid for two years."] {
        answer(&mut tx, ids[0], "action_add_note", note)
            .await
            .unwrap();
    }
    let history = exceptions(&tx, &ids[..1])
        .related(&mut tx, "event_ids")
        .await
        .unwrap();
    assert_eq!(
        history.cells(&mut tx, "note").await.unwrap(),
        ["Paid for two years.", "Asked the buyer."].map(installed::text)
    );
    tx.rollback().await.unwrap();
}

#[test]
fn the_form_shows_the_evidence_and_the_buttons_that_fit_the_exception() {
    big_stack(form_body);
}

async fn form_body() {
    let (db, orm) = install().await;
    let mut tx = begin(&orm, SUPERUSER_ID.get()).await;
    let main = xml_id(&mut tx, "base", "main_company").await;
    let accountant = person(&mut tx, main, "group_account_user", "accountant").await;
    tx.commit().await.unwrap();
    let orm = policy_orm(&db, &orm).await;
    let mut tx = begin(&orm, accountant).await;
    let screen = open(&mut tx, "action_exception_all").await;
    let evidence: [(&str, &[&str]); 4] = [
        (
            "amount",
            &[
                "expected_amount",
                "ratio",
                "basis_level",
                "basis_count",
                "basis_from",
            ],
        ),
        ("account", &["expected_account_id"]),
        ("duplicate", &["related_move_id"]),
        (
            "bank",
            &[
                "partner_bank_id",
                "bank_number",
                "bank_previous",
                "changed_on",
                "changed_by",
            ],
        ),
    ];
    let special: Vec<&str> = evidence
        .iter()
        .flat_map(|(_, fields)| *fields)
        .copied()
        .collect();
    for (kind, expected) in evidence {
        let (_, fields) = shown(&screen, kind, "open");
        let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
        let own: Vec<&str> = fields
            .iter()
            .filter(|field| special.contains(field))
            .copied()
            .collect();
        assert_eq!(own, expected, "{kind}");
        for field in [
            "summary",
            "state",
            "confidence",
            "impact",
            "note",
            "event_ids",
        ] {
            assert!(fields.contains(&field), "{kind}: {field}");
        }
    }

    let decide = [
        "action_mark_corrected",
        "action_no_action",
        "action_add_note",
    ];
    let undo = ["action_add_note", "action_reopen"];
    for (kind, state, first, last) in [
        ("amount", "open", &decide[..], &["action_open_similar"][..]),
        ("account", "corrected", &undo, &["action_open_similar"]),
        ("duplicate", "valid", &undo, &["action_open_related"]),
        ("duplicate", "closed", &undo, &["action_open_related"]),
        ("bank", "open", &decide, &[]),
        ("bank", "corrected", &undo, &[]),
        // a verified bank account stays verified
        ("bank", "valid", &["action_add_note"], &[]),
    ] {
        let expected = [first, &["action_open_document"], last].concat();
        assert_eq!(shown(&screen, kind, state).0, expected, "{kind} {state}");
    }
    tx.rollback().await.unwrap();
}

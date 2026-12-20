// SPDX-License-Identifier: MIT OR Apache-2.0
//! Invoice pivot and graph amounts are company-currency amounts of the posted documents, on the
//! ordinary route and on the `account_htap` projection.
#![allow(
    clippy::unwrap_used,
    clippy::panic,
    clippy::expect_used,
    reason = "integration assertions"
)]
#[path = "../../erp-cli/tests/support/accounting.rs"]
mod accounting;

use accounting::*;
use erp_modules::{InitOptions, ModuleName};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::json;
use erp_sdk::{Command, Context, SUPERUSER_ID};
use erp_testkit::TestDb;

const MIXED: &str = "Mixed Currency Customer";
const CONTROL: &str = "Control Customer";
const SINGLE: &str = "Single Currency Customer";
const VENDOR: &str = "Single Currency Vendor";
const PIVOT_KEYS: [&str; 5] = [
    "__count",
    "amount_untaxed:sum",
    "amount_tax:sum",
    "amount_total:sum",
    "amount_residual:sum",
];
const PIVOT_AGGREGATES: [&str; 5] = [
    "amount_untaxed:sum",
    "amount_tax:sum",
    "amount_total:sum",
    "amount_residual:sum",
    "__count",
];
const GRAPH_KEYS: [&str; 2] = ["__count", "amount_total:sum"];
const GRAPH_AGGREGATES: [&str; 2] = ["__count", "amount_total:sum"];
const PIVOT_SETS: [&[&str]; 4] = [
    &[],
    &["partner_id"],
    &["move_type"],
    &["partner_id", "move_type"],
];
const GRAPH_SETS: [&[&str]; 3] = [
    &["partner_id"],
    &["move_type"],
    &["partner_id", "move_type"],
];

#[test]
fn invoice_pivot_and_graph_use_company_currency() {
    big_stack(check);
}

/// A fresh database with `account_reporting`, and `account_htap` when `with_htap`.
async fn install(with_htap: bool) -> (TestDb, erp_sdk::Orm, i64) {
    let db = TestDb::builder().pool_size(8).create().await.unwrap();
    let sys = system(&db, None);
    let init = Box::pin(sys.initialize(InitOptions::new().with_skip_auto_install(true)))
        .await
        .unwrap();
    let installed = Box::pin(sys.button_immediate_install(
        &init.orm.env(SUPERUSER_ID, Context::new()),
        &[ModuleName::new("account_reporting").unwrap()],
    ))
    .await
    .unwrap();
    let orm = if with_htap {
        let installed = Box::pin(sys.button_immediate_install(
            &installed.orm.env(SUPERUSER_ID, Context::new()),
            &[ModuleName::new("account_htap").unwrap()],
        ))
        .await
        .unwrap();
        installed.orm
    } else {
        installed.orm
    };
    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    let company = main_company(&mut tx).await;
    tx.commit().await.unwrap();
    periods(&orm, company).await;
    (db, orm, company)
}

/// A posted customer invoice of one line of `amount` in `currency` (the company's when `None`).
async fn invoice(
    tx: &mut Transaction,
    company: i64,
    currency: Option<i64>,
    partner: i64,
    amount: &str,
    date: Date,
) -> Records {
    let line = Command::create(
        RawVals::new()
            .set_cell("name", text("Service"))
            .set_cell("quantity", Cell::Decimal(num("1")))
            .set_cell("price_unit", Cell::Decimal(num(amount))),
    );
    let mut vals = RawVals::new()
        .set_cell("move_type", text("out_invoice"))
        .set_cell("partner_id", Cell::Id(partner))
        .set_cell("invoice_date", Cell::Date(date))
        .set_cell("date", Cell::Date(date))
        .set_commands("invoice_line_ids", vec![line]);
    if let Some(currency) = currency {
        vals = vals.set_cell("currency_id", Cell::Id(currency));
    }
    let created = moves(tx, company).create(tx, vec![vals]).await.unwrap();
    created.call::<(), ()>(tx, "action_post", ()).await.unwrap();
    created
}

/// The sum of the company balances of the posted receivable items of `partner`.
async fn receivable_balance(tx: &mut Transaction, partner: i64, account: i64) -> Decimal {
    tx.query(
        "SELECT coalesce(sum(l.balance), 0)::text FROM account_move_line l \
         JOIN account_move m ON m.id = l.move_id \
         WHERE m.state = 'posted' AND l.partner_id = $1 AND l.account_id = $2",
        &[&partner, &account],
    )
    .await
    .unwrap()[0]
        .get::<_, String>(0)
        .parse::<Decimal>()
        .unwrap()
}

/// The shipped grouped read of posted invoices, with `filter` added to the domain.
async fn grouped(
    tx: &mut Transaction,
    filter: Option<Domain>,
    sets: &[&[&str]],
    aggregates: &[&str],
) -> Vec<Vec<Value>> {
    let mut domain = Domain::from_json(&json!([
        [
            "move_type",
            "in",
            [
                "out_invoice",
                "out_refund",
                "in_invoice",
                "in_refund",
                "out_receipt",
                "in_receipt"
            ]
        ],
        ["state", "=", "posted"]
    ]))
    .unwrap();
    if let Some(filter) = filter {
        domain = domain & filter;
    }
    tx.env()
        .records("account.move")
        .unwrap()
        .formatted_read_grouping_sets(
            tx,
            erp_sdk::web::FormattedReadGroupingSets {
                domain,
                grouping_sets: sets
                    .iter()
                    .map(|set| set.iter().map(|c| (*c).to_owned()).collect())
                    .collect(),
                aggregates: aggregates.iter().map(|a| (*a).to_owned()).collect(),
                order: None,
            },
        )
        .await
        .unwrap()
}

fn projected(tx: &Transaction) -> bool {
    tx.captured()
        .iter()
        .any(|s| s.contains("pg_catalog,erp_htap,public"))
}

/// The row of a grouped set whose values name `name`.
fn row_of<'a>(set: &'a [Value], name: &str) -> &'a Value {
    set.iter()
        .find(|row| format!("{row:?}").contains(name))
        .unwrap_or_else(|| panic!("no row for {name:?} in {set:#?}"))
}

fn count(row: &Value) -> i64 {
    match row {
        Value::Map(map) => match map.get("__count") {
            Some(Value::Int(value)) => *value,
            other => panic!("__count is {other:?} in {row:?}"),
        },
        other => panic!("not a row: {other:?}"),
    }
}

fn measure(row: &Value, key: &str) -> Decimal {
    match row {
        Value::Map(map) => match map.get(key) {
            Some(Value::Decimal(value)) => *value,
            other => panic!("{key} is {other:?} in {row:?}"),
        },
        other => panic!("not a row: {other:?}"),
    }
}

/// The values of `keys` of every row, as text, per grouping set.
fn digest(sets: &[Vec<Value>], keys: &[&str]) -> Vec<Vec<String>> {
    sets.iter()
        .map(|set| {
            set.iter()
                .map(|row| {
                    keys.iter()
                        .map(|key| match row {
                            Value::Map(map) => format!("{:?}", map.get(*key)),
                            other => format!("{other:?}"),
                        })
                        .collect::<Vec<_>>()
                        .join(" | ")
                })
                .collect()
        })
        .collect()
}

struct Route {
    pivot: Vec<Vec<Value>>,
    pivot_routed: bool,
    graph: Vec<Vec<Value>>,
    graph_routed: bool,
    filtered: Vec<Vec<Value>>,
    mixed_balance: Decimal,
    control_balance: Decimal,
    single_balance: Decimal,
    bill_header: [Decimal; 4],
    credit_header: [Decimal; 4],
    control_total: Decimal,
    control_residual: Decimal,
}

/// The four native header amounts of `document`: untaxed, tax, total, residual.
async fn header_amounts(tx: &mut Transaction, document: &Records) -> [Decimal; 4] {
    [
        decimal(document, tx, "amount_untaxed").await,
        decimal(document, tx, "amount_tax").await,
        decimal(document, tx, "amount_total").await,
        decimal(document, tx, "amount_residual").await,
    ]
}

/// The four monetary cells of a row, in the order of [`header_amounts`].
fn cells_of(row: &Value) -> [Decimal; 4] {
    [
        measure(row, "amount_untaxed:sum"),
        measure(row, "amount_tax:sum"),
        measure(row, "amount_total:sum"),
        measure(row, "amount_residual:sum"),
    ]
}

/// The row of the move-type grouping whose key is `move_type`.
fn row_by_move_type<'a>(pivot: &'a [Vec<Value>], move_type: &str) -> &'a Value {
    row_of(&pivot[2], move_type)
}

async fn route(with_htap: bool) -> Route {
    let (db, orm, company) = install(with_htap).await;
    let mut tx = erp_testkit::begin_audited_fixture(&orm, SUPERUSER_ID)
        .await
        .unwrap();
    let b = books(&mut tx, company).await;
    let mixed = partner(&mut tx, MIXED).await;
    let control = partner(&mut tx, CONTROL).await;
    let single = partner(&mut tx, SINGLE).await;
    let xqt = tx
        .env()
        .records("res.currency")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("name", text("XQT"))
                    .set_cell("symbol", text("XQT"))
                    .set_cell("rounding", Cell::Decimal(num("0.01")))
                    .set_cell("active", Cell::Bool(true)),
            ],
        )
        .await
        .unwrap()
        .ids()[0];
    // 4 XQT per company unit: 200 XQT convert to 50 in the company currency.
    tx.env()
        .records("res.currency.rate")
        .unwrap()
        .create(
            &mut tx,
            vec![
                RawVals::new()
                    .set_cell("currency_id", Cell::Id(xqt))
                    .set_cell("company_id", Cell::Id(company))
                    .set_cell("name", Cell::Date(d(2024, 1, 1)))
                    .set_cell("rate", Cell::Decimal(num("4"))),
            ],
        )
        .await
        .unwrap();
    invoice(&mut tx, company, None, mixed, "100", d(2024, 2, 15)).await;
    invoice(&mut tx, company, Some(xqt), mixed, "200", d(2024, 2, 16)).await;
    let control_a = invoice(&mut tx, company, None, control, "100", d(2024, 2, 15)).await;
    let control_b = invoice(&mut tx, company, None, control, "40", d(2024, 2, 16)).await;
    invoice(&mut tx, company, None, single, "30", d(2024, 2, 17)).await;
    let vendor = partner(&mut tx, VENDOR).await;
    let bill = posted_invoice(&mut tx, &b, "in_invoice", vendor, "70", d(2024, 2, 18)).await;
    let credit = posted_invoice(&mut tx, &b, "out_refund", control, "25", d(2024, 2, 19)).await;
    let bill_header = header_amounts(&mut tx, &bill).await;
    let credit_header = header_amounts(&mut tx, &credit).await;
    // The control partner's two invoices and its credit note, as their native headers report them.
    let control_total = decimal(&control_a, &mut tx, "amount_total").await
        + decimal(&control_b, &mut tx, "amount_total").await
        + credit_header[2];
    let control_residual = decimal(&control_a, &mut tx, "amount_residual").await
        + decimal(&control_b, &mut tx, "amount_residual").await
        + credit_header[3];
    let mixed_balance = receivable_balance(&mut tx, mixed, b.receivable).await;
    let control_balance = receivable_balance(&mut tx, control, b.receivable).await;
    let single_balance = receivable_balance(&mut tx, single, b.receivable).await;
    tx.commit().await.unwrap();

    let mut tx = orm.begin(SUPERUSER_ID).await.unwrap();
    tx.capture_statements(true);
    let pivot = grouped(&mut tx, None, &PIVOT_SETS, &PIVOT_AGGREGATES).await;
    let pivot_routed = projected(&tx);
    tx.capture_statements(true);
    let graph = grouped(&mut tx, None, &GRAPH_SETS, &GRAPH_AGGREGATES).await;
    let graph_routed = projected(&tx);
    tx.capture_statements(false);
    let filter = Domain::from_json(&json!([["partner_id", "=", mixed]])).unwrap();
    let filtered = grouped(&mut tx, Some(filter), &[&[]], &PIVOT_AGGREGATES).await;
    tx.rollback().await.unwrap();
    drop(orm);
    db.cleanup().await.unwrap();
    Route {
        pivot,
        pivot_routed,
        graph,
        graph_routed,
        filtered,
        mixed_balance,
        control_balance,
        single_balance,
        bill_header,
        credit_header,
        control_total,
        control_residual,
    }
}

async fn check() {
    let plain = route(false).await;
    let htap = route(true).await;

    assert!(
        !plain.pivot_routed && !plain.graph_routed,
        "the ordinary route read the projection"
    );
    assert!(
        htap.pivot_routed && htap.graph_routed,
        "the htap route did not read the projection"
    );
    assert_eq!(
        digest(&htap.pivot, &PIVOT_KEYS),
        digest(&plain.pivot, &PIVOT_KEYS),
        "pivot differs between the htap and ordinary routes"
    );
    assert_eq!(
        digest(&htap.graph, &GRAPH_KEYS),
        digest(&plain.graph, &GRAPH_KEYS),
        "graph differs between the htap and ordinary routes"
    );
    assert_eq!(plain.mixed_balance, num("150"));
    for (label, route) in [("ordinary", &plain), ("htap", &htap)] {
        let bill_row = row_by_move_type(&route.pivot, "in_invoice");
        let refund_row = row_by_move_type(&route.pivot, "out_refund");
        assert_eq!(
            cells_of(bill_row),
            route.bill_header,
            "{label} vendor bill sign"
        );
        assert_eq!(
            cells_of(refund_row),
            route.credit_header,
            "{label} credit note sign"
        );
    }
    assert_eq!(plain.control_balance, num("115"));
    assert_eq!(plain.single_balance, num("30"));
    assert_eq!(htap.mixed_balance, num("150"));

    for (label, route) in [("ordinary", &plain), ("htap", &htap)] {
        // Partner rows: the mixed partner (150 company units) next to two single-currency
        // partners, each row keyed by its own partner and not by its position.
        let pivot_mixed = row_of(&route.pivot[1], MIXED);
        assert_eq!(
            measure(pivot_mixed, "amount_total:sum"),
            num("150"),
            "{label} mixed total"
        );
        assert_eq!(
            measure(pivot_mixed, "amount_residual:sum"),
            num("150"),
            "{label} mixed residual"
        );
        assert_eq!(
            measure(pivot_mixed, "amount_untaxed:sum"),
            num("150"),
            "{label} mixed untaxed"
        );
        assert_eq!(
            measure(pivot_mixed, "amount_tax:sum"),
            num("0"),
            "{label} mixed tax"
        );
        let pivot_control = row_of(&route.pivot[1], CONTROL);
        assert_eq!(
            measure(pivot_control, "amount_total:sum"),
            route.control_total,
            "{label} control total"
        );
        assert_eq!(
            measure(pivot_control, "amount_residual:sum"),
            route.control_residual,
            "{label} control residual"
        );
        assert_eq!(count(pivot_control), 3, "{label} control count");
        let pivot_single = row_of(&route.pivot[1], SINGLE);
        assert_eq!(
            measure(pivot_single, "amount_total:sum"),
            num("30"),
            "{label} single total"
        );
        let graph_mixed = row_of(&route.graph[0], MIXED);
        assert_eq!(
            measure(graph_mixed, "amount_total:sum"),
            num("150"),
            "{label} graph total"
        );
        // The grand total row is the sum of the partner rows, plus the vendor bill's native total
        // (the vendor is the only partner not in the customer rows).
        let grand = measure(&route.pivot[0][0], "amount_total:sum");
        let partners = measure(pivot_mixed, "amount_total:sum")
            + measure(pivot_control, "amount_total:sum")
            + measure(pivot_single, "amount_total:sum");
        assert_eq!(
            grand,
            partners + route.bill_header[2],
            "{label} grand total"
        );
        // Filter: the mixed partner alone.
        let filtered = measure(&route.filtered[0][0], "amount_total:sum");
        assert_eq!(filtered, num("150"), "{label} filtered total");
    }
}

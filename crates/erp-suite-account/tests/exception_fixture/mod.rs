// SPDX-License-Identifier: MIT OR Apache-2.0
//! An installation with Accounting Exceptions, the books of a company, and the check itself.
use erp_addon_base::ir_actions::ActionId;
use erp_addon_base::server_action::{RunRequest, run_server_action};
use erp_sdk::jobs::{StepArgs, StepOutcome};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::Value as Json;
use erp_sdk::{Command, Orm, RealId, UserId};
use erp_testkit::TestDb;

use super::installed::{self, account, company, journal, text, user, xml_id};

pub const KIND: &str = "account_exceptions.scan";
pub const CONFIG: &str = "account.exception.config";

pub async fn install() -> (TestDb, Orm) {
    assert_eq!(erp_addon_account_exceptions::job_kinds().len(), 1);
    installed::install("account_exceptions").await
}

pub struct Books {
    pub company: i64,
    pub journal: i64,
    pub debit: i64,
    pub credit: i64,
}

pub async fn books(tx: &mut Transaction, name: &str) -> Books {
    let main = xml_id(tx, "base", "main_company").await;
    let company = company(tx, main, name).await;
    Books {
        company,
        journal: journal(tx, company, "GEN").await,
        debit: account(tx, company, "600000", "expense").await,
        credit: account(tx, company, "210000", "liability_current").await,
    }
}

/// The company's business date, `days` ago.
pub async fn day(tx: &mut Transaction, company: i64, days: i32) -> Date {
    tx.query(
        "SELECT (transaction_timestamp() AT TIME ZONE tz)::date - $2::int4 \
         FROM res_company WHERE id = $1",
        &[&company, &days],
    )
    .await
    .unwrap()[0]
        .get(0)
}

pub async fn configure(tx: &mut Transaction, company: i64, vals: RawVals) -> Result<Records> {
    tx.savepoint(async |tx| {
        tx.env()
            .with_company(company)?
            .records(CONFIG)?
            .create(tx, vec![vals])
            .await
    })
    .await
}

pub async fn change(
    tx: &mut Transaction,
    config: &Records,
    field: &'static str,
    value: Cell,
) -> Result<()> {
    let config = config.with_env(tx.env().with_company(config.env().company_id()?.unwrap())?);
    let vals = RawVals::new().set_cell(field, value);
    tx.savepoint(async |tx| config.write(tx, vals).await).await
}

/// One step of the job, continuing from `progress`.
pub async fn step(tx: &mut Transaction, progress: Option<Json>) -> StepOutcome {
    let args = StepArgs {
        payload: Json::Null,
        progress,
        attempt: 1,
    };
    tx.env()
        .records("account.exception.scan")
        .unwrap()
        .call(tx, "_scan", (args,))
        .await
        .unwrap()
}

pub async fn begin(orm: &Orm, user: i64) -> Transaction {
    erp_testkit::begin_audited_fixture(orm, UserId::new(user).unwrap())
        .await
        .unwrap()
}

pub async fn check_now(tx: &mut Transaction, config: i64) -> Result<String> {
    let action: Value = tx
        .env()
        .records(CONFIG)?
        .browse([config])?
        .call(tx, "action_check_now", ())
        .await?;
    let Value::Json(action) = action else {
        panic!("a notification was expected, not {action:?}");
    };
    assert_eq!(action["tag"], "display_notification");
    Ok(action["params"]["message"].as_str().unwrap().to_owned())
}

/// A company that buys, sells and closes its months, with its checks set up.
pub struct Shop {
    pub company: i64,
    /// Of type sale, purchase and general.
    pub invoices: i64,
    pub bills: i64,
    pub general: i64,
    pub income: i64,
    pub expense: i64,
    pub other_expense: i64,
    pub accrued: i64,
    pub settings: Records,
}

pub async fn shop(tx: &mut Transaction, name: &str) -> Shop {
    let main = xml_id(tx, "base", "main_company").await;
    let company = company(tx, main, name).await;
    account(tx, company, "121000", "asset_receivable").await;
    account(tx, company, "211000", "liability_payable").await;
    let general = journal(tx, company, "GEN").await;
    let mut kinds = Vec::new();
    for (code, kind) in [("INV", "sale"), ("BILL", "purchase")] {
        let id = journal(tx, company, code).await;
        tx.execute(
            "UPDATE account_journal SET type = $2 WHERE id = $1",
            &[&id, &kind],
        )
        .await
        .unwrap();
        kinds.push(id);
    }
    tx.invalidate_model("account.journal", None).await.unwrap();
    Shop {
        company,
        invoices: kinds[0],
        bills: kinds[1],
        general,
        income: account(tx, company, "400000", "income").await,
        expense: account(tx, company, "600000", "expense").await,
        other_expense: account(tx, company, "610000", "expense").await,
        accrued: account(tx, company, "219000", "liability_current").await,
        settings: configure(tx, company, RawVals::new()).await.unwrap(),
    }
}

pub fn num(value: &str) -> Decimal {
    value.parse().unwrap()
}

/// A record of `model` with nothing but a name.
pub async fn named(tx: &mut Transaction, model: &'static str, name: &str) -> i64 {
    tx.env()
        .records(model)
        .unwrap()
        .create(tx, vec![RawVals::new().set_cell("name", text(name))])
        .await
        .unwrap()
        .int()
        .unwrap()
}

/// An invoice or bill line without taxes.
pub fn sold(product: Option<i64>, account: i64, quantity: &str, price: &str) -> RawVals {
    RawVals::new()
        .set_cell("name", text("Service"))
        .set_cell("product_id", product.map_or(Cell::Null, Cell::Id))
        .set_cell("account_id", Cell::Id(account))
        .set_cell("quantity", Cell::Decimal(num(quantity)))
        .set_cell("price_unit", Cell::Decimal(num(price)))
        .set_commands("tax_ids", [Command::clear()])
}

/// A side of a journal entry; a positive `amount` is a debit.
pub fn leg(account: i64, partner: Option<i64>, amount: &str) -> RawVals {
    RawVals::new()
        .set_cell("name", text("Accrual"))
        .set_cell("account_id", Cell::Id(account))
        .set_cell("partner_id", partner.map_or(Cell::Null, Cell::Id))
        .set_cell("balance", Cell::Decimal(num(amount)))
}

impl Shop {
    /// A document of `kind` dated `days` ago.
    pub async fn document(
        &self,
        tx: &mut Transaction,
        kind: &str,
        partner: Option<i64>,
        days: i32,
        lines: Vec<RawVals>,
    ) -> RawVals {
        let date = Cell::Date(day(tx, self.company, days).await);
        let (journal, items) = match kind {
            "entry" => (self.general, "line_ids"),
            kind if kind.starts_with("in_") => (self.bills, "invoice_line_ids"),
            _ => (self.invoices, "invoice_line_ids"),
        };
        let vals = RawVals::new()
            .set_cell("move_type", text(kind))
            .set_cell("company_id", Cell::Id(self.company))
            .set_cell("journal_id", Cell::Id(journal))
            .set_cell("partner_id", partner.map_or(Cell::Null, Cell::Id))
            .set_cell("date", date.clone())
            .set_commands(items, lines.into_iter().map(Command::create));
        if kind == "entry" {
            vals
        } else {
            vals.set_cell("invoice_date", date)
        }
    }

    /// Posts the documents, long enough ago to be checked, in their order.
    pub async fn post(&self, tx: &mut Transaction, documents: Vec<RawVals>) -> Vec<i64> {
        let entries = self.entries(tx, &[]).create(tx, documents).await.unwrap();
        entries.call::<_, ()>(tx, "action_post", ()).await.unwrap();
        self.settle(tx).await;
        entries.ids()
    }

    /// Entries in the company.
    pub fn entries(&self, tx: &Transaction, ids: &[i64]) -> Records {
        tx.env()
            .with_company(self.company)
            .unwrap()
            .records("account.move")
            .unwrap()
            .browse(ids.iter().copied())
            .unwrap()
    }

    /// Lets posted entries of the company go back to draft.
    pub async fn allow_reset(&self, tx: &mut Transaction) {
        tx.execute(
            "UPDATE res_company SET allow_posted_reset = true WHERE id = $1",
            &[&self.company],
        )
        .await
        .unwrap();
        tx.invalidate_model("res.company", None).await.unwrap();
    }

    /// Lets the postings of this test pass for an hour old.
    pub async fn settle(&self, tx: &mut Transaction) {
        tx.execute(
            "UPDATE account_move_line SET write_date = now() AT TIME ZONE 'UTC' - interval '1 hour' \
             WHERE company_id = $1 AND write_date > now() AT TIME ZONE 'UTC' - interval '1 hour'",
            &[&self.company],
        )
        .await
        .unwrap();
        tx.invalidate_model("account.move.line", None)
            .await
            .unwrap();
    }

    /// Reads the entries since the start of the checks once more at the next check.
    pub async fn restart(&self, tx: &mut Transaction) {
        tx.execute(
            "UPDATE account_exception_scan SET mark = NULL WHERE company_id = $1",
            &[&self.company],
        )
        .await
        .unwrap();
    }

    /// Checks what was posted since the last check, and returns how many findings are new.
    pub async fn check(&self, tx: &mut Transaction) -> i64 {
        let outcome = step(tx, None).await;
        assert!(outcome.finished);
        let error: Option<String> = tx
            .query(
                "SELECT last_error FROM account_exception_scan WHERE company_id = $1",
                &[&self.company],
            )
            .await
            .unwrap()[0]
            .get(0);
        assert_eq!(error, None);
        outcome.progress["found"].as_i64().unwrap()
    }
}

/// The columns `names` of the findings of `entries` as text, in the order they were made.
pub async fn facts(tx: &mut Transaction, entries: &[i64], names: &str) -> Vec<Vec<String>> {
    let columns: Vec<String> = names
        .split(' ')
        .map(|name| format!("COALESCE({name}::text, '')"))
        .collect();
    tx.query(
        &format!(
            "SELECT ARRAY[{}] FROM account_exception WHERE move_id = ANY($1::int8[]) ORDER BY id",
            columns.join(", ")
        ),
        &[&entries],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| row.get(0))
    .collect()
}

/// The history of the findings of `entries`: what happened and who did it, oldest first.
pub async fn events(tx: &mut Transaction, entries: &[i64]) -> Vec<(String, i64)> {
    tx.query(
        "SELECT v.action::text, v.user_id::int8 FROM account_exception_event v \
         JOIN account_exception e ON e.id = v.exception_id \
         WHERE e.move_id = ANY($1::int8[]) ORDER BY v.id",
        &[&entries],
    )
    .await
    .unwrap()
    .iter()
    .map(|row| (row.get(0), row.get(1)))
    .collect()
}

/// Eight prices with the median 100; the spread of their logarithms is 0.24173.
pub const PRICES: [&str; 8] = ["80", "90", "95", "100", "105", "110", "120", "130"];
/// Enough of them that one more price does not widen the spread much.
pub const MANY: [&str; 16] = [
    "80", "90", "95", "100", "105", "110", "120", "130", "80", "90", "95", "100", "105", "110",
    "120", "130",
];

/// Posts one document for each price, dated from 300 to 20 days ago.
pub async fn history(
    tx: &mut Transaction,
    s: &Shop,
    kind: &str,
    partner: Option<i64>,
    prices: &[&str],
    line: impl Fn(&str) -> Vec<RawVals>,
) -> Vec<i64> {
    let mut documents = Vec::new();
    let gap = 280 / i32::try_from(prices.len()).unwrap();
    for (n, price) in (0..).zip(prices) {
        documents.push(
            s.document(tx, kind, partner, 300 - gap * n, line(price))
                .await,
        );
    }
    s.post(tx, documents).await
}

pub async fn one(
    tx: &mut Transaction,
    s: &Shop,
    kind: &str,
    partner: Option<i64>,
    lines: Vec<RawVals>,
) -> i64 {
    let document = s.document(tx, kind, partner, 1, lines).await;
    s.post(tx, vec![document]).await[0]
}

/// The reversal that the credit note window makes of `entry`, dated `date`.
pub async fn reverse(
    tx: &mut Transaction,
    s: &Shop,
    entry: i64,
    method: &str,
    date: Date,
) -> Records {
    let wizard = s
        .entries(tx, &[])
        .env()
        .records("account.move.reversal")
        .unwrap()
        .create(
            tx,
            vec![
                RawVals::new()
                    .set_cell("move_id", Cell::Id(entry))
                    .set_cell("date", Cell::Date(date))
                    .set_cell("refund_method", text(method)),
            ],
        )
        .await
        .unwrap();
    let Value::Json(action) = wizard
        .call::<_, Value>(tx, "reverse_moves", ())
        .await
        .unwrap()
    else {
        panic!("the reversal opens");
    };
    let reversal = s.entries(tx, &[action["res_id"].as_i64().unwrap()]);
    s.settle(tx).await;
    reversal
}

/// Columns of a finding and their SQL values.
pub type Columns<'a> = &'a [(&'a str, &'a str)];

/// A stored finding on `entry`; the check that writes them has its own tests.
pub async fn finding(tx: &mut Transaction, company: i64, entry: i64, extra: Columns<'_>) -> i64 {
    let mut vals = vec![
        ("kind", "'amount'"),
        ("state", "'open'"),
        ("confidence", "'high'"),
        ("impact", "50"),
        ("signature", "'a:1'"),
    ];
    for (column, value) in extra {
        vals.retain(|(name, _)| name != column);
        vals.push((column, value));
    }
    let (columns, values): (Vec<&str>, Vec<&str>) = vals.into_iter().unzip();
    let id = tx
        .query(
            &format!(
                "INSERT INTO account_exception (company_id, currency_id, move_id, {}) \
                 SELECT c.id, c.currency_id, $2, {} FROM res_company c WHERE c.id = $1 \
                 RETURNING id::int8",
                columns.join(", "),
                values.join(", ")
            ),
            &[&company, &entry],
        )
        .await
        .unwrap()[0]
        .get(0);
    tx.invalidate_model("account.exception", None)
        .await
        .unwrap();
    id
}

pub fn exceptions(tx: &Transaction, ids: &[i64]) -> Records {
    tx.env()
        .records("account.exception")
        .unwrap()
        .browse(ids.iter().copied())
        .unwrap()
}

/// `method` with the answer of its prompt.
pub async fn answer(tx: &mut Transaction, id: i64, method: &'static str, note: &str) -> Result<()> {
    tx.savepoint(async |tx| {
        exceptions(tx, &[id])
            .call(tx, method, (note.to_owned(),))
            .await
    })
    .await
}

pub async fn reopen(tx: &mut Transaction, id: i64) -> Result<()> {
    tx.savepoint(async |tx| exceptions(tx, &[id]).call(tx, "action_reopen", ()).await)
        .await
}

/// Runs the bound action `name` on `ids` and returns what it says.
pub async fn bulk(tx: &mut Transaction, name: &str, ids: &[i64]) -> Result<String> {
    let action = ActionId::new(xml_id(tx, "account_exceptions", name).await).unwrap();
    let ids: Vec<RealId> = ids.iter().map(|id| RealId::new(*id).unwrap()).collect();
    let result = tx
        .savepoint(async |tx| {
            let env = tx.env();
            let request = RunRequest::new(action, "account.exception", &ids);
            run_server_action(tx, &env, &request).await
        })
        .await?;
    let result = result.unwrap().into_value();
    assert_eq!(result["tag"], "display_notification");
    Ok(result["params"]["message"].as_str().unwrap().to_owned())
}

/// A user of `company` in an accounting group.
pub async fn person(tx: &mut Transaction, company: i64, group: &str, name: &str) -> i64 {
    let group = xml_id(tx, "account", group).await;
    user(tx, company, group, name).await
}

/// Commits, and starts the next request of `user`.
pub async fn next(orm: &Orm, tx: &mut Transaction, user: i64) -> Transaction {
    tx.commit().await.unwrap();
    begin(orm, user).await
}

/// Makes `entry` a confidential one, which nobody but the superuser reads.
pub async fn hide(tx: &mut Transaction, entry: i64) {
    let model: i64 = tx
        .query(
            "SELECT id::int8 FROM ir_model WHERE model = 'account.move'",
            &[],
        )
        .await
        .unwrap()[0]
        .get(0);
    let rule = RawVals::new()
        .set_cell("name", text("A confidential entry"))
        .set_cell("model_id", Cell::Id(model))
        .set_cell("operation", text("r"))
        .set_cell("domain", text(&format!("[('id', '!=', {entry})]")));
    tx.env()
        .records("ir.access")
        .unwrap()
        .create(tx, vec![rule])
        .await
        .unwrap();
}

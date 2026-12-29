// SPDX-License-Identifier: MIT OR Apache-2.0
//! Exceptions in posted journal entries. An hourly job, run as the internal user this addon
//! ships, reads the entries posted since its last run in each company that is set up for it
//! (`account.exception.config`), and the vendor bank accounts that changed since, and keeps what it
//! finds, with the evidence, for an accountant to review (`account.exception`). It never changes or
//! blocks a document, and nothing of it runs while an entry is posted.

use std::time::Duration;

use erp_sdk::jobs::{HandlerRef, JobKindDecl, JobKindRequirement, Schedule};
use erp_sdk::prelude::*;
use erp_sdk::serde_json::{Value as Json, json};
use erp_sdk::settings::ParameterDecl;

erp_sdk::addon!(
    name = "account_exceptions",
    exact_only = true,
    depends = ["base", "web", "account"]
);

mod banks;
mod config;
mod copies;
mod detect;
mod finding;
mod history;
mod notice;
mod review;
pub mod rules;
mod scan;
mod store;
mod texts;

pub use banks::BILLS;

const KIND: &str = "account_exceptions.scan";
/// The internal user the job runs as (`data/res.users.csv`).
const WORKER: &str = "account_exceptions.user_checker";
/// Most journal entries one step of the job reads, each step being one transaction.
pub const SCAN_BATCH: &str = "account_exceptions.scan_batch";

erp_sdk::jobs::register_job_kind!(
    SCAN,
    JobKindDecl::new(
        "account_exceptions",
        KIND,
        HandlerRef::Step {
            model: "account.exception.scan",
            method: "_scan"
        }
    )
    .schedule(Schedule::every(Duration::from_secs(3600), WORKER))
);

/// Keeps the job linked into each binary that runs accounting jobs.
pub fn job_kinds() -> &'static [JobKindRequirement] {
    std::hint::black_box(&SCAN);
    &REQUIRED
}

const REQUIRED: [JobKindRequirement; 1] = [JobKindRequirement::new(
    KIND,
    "erp-addon-account-exceptions",
)];

fn parameters() -> Result<Vec<ParameterDecl>> {
    Ok(vec![ParameterDecl::integer(
        SCAN_BATCH,
        "Accounting exceptions: journal entries checked in one step",
        300,
        (1, 1000),
    )?])
}
erp_sdk::system_parameters!(parameters);

fn db(err: impl std::fmt::Display) -> Error {
    Error::db(format!("Accounting exceptions query failed: {err}"))
}

async fn only_accounting_users(tx: &mut Transaction, env: &Env, what: &str) -> Result<()> {
    if env.su() || tx.has_group(env, "account.group_account_user").await? {
        return Ok(());
    }
    Err(Error::access(format!("Only accounting users can {what}.")))
}

/// The action that shows `message` to the user.
fn notification(message: &str) -> Json {
    json!({
        "type": "ir.actions.client",
        "tag": "display_notification",
        "params": {"message": message, "type": "success"},
    })
}

fn counted(count: i64, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

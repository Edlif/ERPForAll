// SPDX-License-Identifier: MIT OR Apache-2.0
//! Employee expenses, advances, cost analysis and reimbursement.
erp_sdk::addon!(
    name = "hr_expense",
    depends = [
        "approvals",
        "base",
        "web",
        "hr",
        "mail",
        "account",
        "project",
        "reporting"
    ]
);

mod accounting;
mod analysis;
mod approvals;
mod history;
mod models;
mod move_guard;
mod workflow;
pub use models::{Advance, Category, Expense, Settlement, Split};
erp_sdk::model_ref!(pub MailThread = "mail.thread");

#[erp_sdk::__private::linkme::distributed_slice(erp_sdk::views::FIELD_WIDGETS)]
#[linkme(crate = erp_sdk::__private::linkme)]
static RECEIPT: erp_sdk::views::WidgetDecl =
    erp_sdk::views::WidgetDecl::new("hr_expense.receipt", &["binary"]);

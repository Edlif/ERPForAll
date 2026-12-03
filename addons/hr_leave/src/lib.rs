// SPDX-License-Identifier: MIT OR Apache-2.0
//! Employee leave, working capacity and company holidays.
erp_sdk::addon!(
    name = "hr_leave",
    depends = ["approvals", "base", "web", "hr", "mail"]
);

mod approvals;
mod entitlement;
mod history;
mod holiday;
mod models;
mod request;
mod schedule;

#[erp_sdk::__private::linkme::distributed_slice(erp_sdk::views::FIELD_WIDGETS)]
#[linkme(crate = erp_sdk::__private::linkme)]
static CLOCK: erp_sdk::views::WidgetDecl =
    erp_sdk::views::WidgetDecl::new("hr_leave.clock", &["integer"]);

#[erp_sdk::__private::linkme::distributed_slice(erp_sdk::views::FIELD_WIDGETS)]
#[linkme(crate = erp_sdk::__private::linkme)]
static WEEKDAY: erp_sdk::views::WidgetDecl =
    erp_sdk::views::WidgetDecl::new("hr_leave.weekday", &["integer"]);

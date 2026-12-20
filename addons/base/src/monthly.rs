// SPDX-License-Identifier: MIT OR Apache-2.0
//! Business dates for transactional tables, independent of analytical projections.
use erp_sdk::MonthlyTable;

macro_rules! monthly {
    ($name:ident, $model:literal, $time:literal, $columns:expr, $globals:expr) => {
        #[erp_sdk::__private::linkme::distributed_slice(erp_sdk::MONTHLY_TABLES)]
        #[linkme(crate = erp_sdk::__private::linkme)]
        static $name: MonthlyTable = MonthlyTable {
            model: $model,
            key: $time,
            columns: $columns,
            globals: $globals,
        };
    };
}
monthly!(SALES, "sale.order", "date_order", &[], &[]);
monthly!(SALES_LINES, "sale.order.line", "date_order", &[], &[]);
monthly!(PURCHASES, "purchase.order", "date_order", &[], &[]);
// The purchase line's related order deadline is not stored.
monthly!(
    PURCHASE_LINES,
    "purchase.order.line",
    "create_date",
    &[],
    &[]
);
monthly!(LEADS, "crm.lead", "create_date", &[], &[]);
monthly!(
    ATTENDANCE,
    "hr.attendance",
    "check_in",
    &["employee_id", "check_out"],
    &["hr_attendance_overlap", "hr_attendance_one_open"]
);
monthly!(
    MOVES,
    "account.move",
    "date",
    &["full_reversal_of_id", "state"],
    &["account_move_full_reversal"]
);
monthly!(
    ITEMS,
    "account.move.line",
    "date",
    &["bill_source_line_id", "dimension_set_id"],
    &["account_move_line_bill_source_set"]
);

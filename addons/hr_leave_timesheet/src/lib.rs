// SPDX-License-Identifier: MIT OR Apache-2.0
//! Leave and holiday capacity for weekly timesheets.
erp_sdk::addon!(
    name = "hr_leave_timesheet",
    depends = ["base", "hr_timesheet", "hr_leave"]
);
use erp_sdk::prelude::*;
erp_sdk::model_ref!(Week = "hr.timesheet.week");
#[extend(Week, addon = "hr_leave_timesheet")]
pub struct LeaveCapacity {}
#[methods(Week, addon = "hr_leave_timesheet")]
impl LeaveCapacity {
    #[method(override)]
    async fn _timesheet_capacity(
        this: &RecordSet<Week>,
        tx: &mut Transaction,
        employee_id: i64,
        start: String,
        end: String,
        _sup: Super,
    ) -> Result<Value> {
        this.env()
            .records("hr.leave.request")?
            .call(tx, "capacity", (employee_id, start, end))
            .await
    }
}

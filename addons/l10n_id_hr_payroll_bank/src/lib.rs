// SPDX-License-Identifier: MIT OR Apache-2.0
erp_sdk::addon!(
    name = "l10n_id_hr_payroll_bank",
    depends = ["base", "hr_payroll_account"]
);
mod beneficiary;
mod file;
mod wizard;

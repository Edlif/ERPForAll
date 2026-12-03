// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

erp_sdk::addon!(name = "test_account_controls", depends = ["account"]);

/// Feature checks resolve group identities through the ORM as well as PostgreSQL.
#[model(
    name = "ir.model.data",
    description = "External ID",
    addon = "test_account_controls"
)]
pub struct ControlTestIdentity {
    #[field(char, required = true)]
    pub module: Option<Arc<str>>,
    #[field(char, required = true)]
    pub name: Option<Arc<str>>,
    #[field(char, required = true)]
    pub model: Option<Arc<str>>,
    #[field(many2one_reference, model_field = "model")]
    pub res_id: i64,
    #[field(boolean, default = false)]
    pub noupdate: bool,
}

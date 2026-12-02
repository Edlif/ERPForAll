// SPDX-License-Identifier: MIT OR Apache-2.0
use erp_sdk::prelude::*;

/// Accounting writes these projections as one native transaction. Generic ORM mutations
/// (including administrator import and duplication) cannot manufacture cost history.
#[model(
    name = "stock.cost.ledger.row",
    kind = "abstract",
    description = "Engine-owned inventory costing row"
)]
pub(crate) struct EngineRow {}
fn immutable() -> Error {
    Error::validation(
        "Inventory costing history is maintained by stock transactions and approved Accounting adjustments.",
    )
}
#[methods(EngineRow, addon = "valuation")]
impl EngineRow {
    #[method(override)]
    async fn create(
        _this: &RecordSet<EngineRow>,
        _tx: &mut Transaction,
        _vals_list: Vec<RawVals>,
        _sup: Super,
    ) -> Result<Records> {
        Err(immutable())
    }
    #[method(override)]
    async fn write(
        _this: &RecordSet<EngineRow>,
        _tx: &mut Transaction,
        _vals: RawVals,
        _sup: Super,
    ) -> Result<()> {
        Err(immutable())
    }
    #[method(override)]
    async fn unlink(
        _this: &RecordSet<EngineRow>,
        _tx: &mut Transaction,
        _sup: Super,
    ) -> Result<()> {
        Err(immutable())
    }
    #[method(override)]
    async fn copy(
        _this: &RecordSet<EngineRow>,
        _tx: &mut Transaction,
        _default: Option<erp_sdk::ValueMap>,
        _sup: Super,
    ) -> Result<Records> {
        Err(immutable())
    }
    #[method(override)]
    async fn upsert(
        _this: &RecordSet<EngineRow>,
        _tx: &mut Transaction,
        _call: erp_sdk::UpsertCall,
        _sup: Super,
    ) -> Result<erp_sdk::UpsertResult> {
        Err(immutable())
    }
}

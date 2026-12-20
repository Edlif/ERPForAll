// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pivot and graph views call the grouped ORM endpoint outside the dynamic report runtime.
use erp_sdk::{prelude::*, web::FormattedReadGroupingSets};

erp_sdk::model_ref!(Invoice = "account.move");

#[methods(Invoice, addon = "account_reporting")]
impl Invoice {
    #[method(override)]
    async fn formatted_read_grouping_sets(
        this: &RecordSet<Invoice>,
        tx: &mut Transaction,
        args: FormattedReadGroupingSets,
        sup: Super,
    ) -> Result<Vec<Vec<Value>>> {
        erp_addon_reporting::storage::read(this.env(), tx, async |tx| {
            sup.call(tx, this.as_records(), (args,)).await
        })
        .await
    }
}

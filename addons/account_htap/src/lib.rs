// SPDX-License-Identifier: MIT OR Apache-2.0
//! Transactional journal projections. Initialize after each source model's schema sync.
use erp_sdk::prelude::*;

erp_sdk::addon!(
    name = "account_htap",
    exact_only = true,
    depends = ["base", "account"]
);

static SOURCES: &[&str] = &["account_move", "account_move_line"];

#[erp_sdk::__private::linkme::distributed_slice(erp_sdk::extensions::EXTENSIONS)]
#[linkme(crate = erp_sdk::__private::linkme)]
static PROJECTIONS: erp_sdk::extensions::Extension =
    erp_sdk::extensions::Extension::new("base.report_storage", "account_htap", &SOURCES);

macro_rules! projection {
    ($model:ident, $name:literal, $extension:ident, $table:literal, $lookup:tt) => {
        erp_sdk::model_ref!($model = $name);
        // Drill actions return to the source and page by date and id.
        #[extend($model, addon = "account_htap", indexes = [("_htap_drill", $lookup)])]
        struct $extension {}

        #[methods($model, addon = "account_htap")]
        impl $extension {
            #[method(override)]
            async fn init(
                this: &RecordSet<$model>,
                tx: &mut Transaction,
                sup: Super,
            ) -> Result<()> {
                sup.call(tx, this.as_records(), ()).await?;
                tx.batch(include_str!("schema.sql")).await?;
                tx.batch(concat!("SELECT erp_htap.provision('", $table, "')"))
                    .await
            }
        }
    };
}

projection!(
    Move,
    "account.move",
    MoveProjection,
    "account_move",
    "(company_id, date, id)"
);
projection!(
    Item,
    "account.move.line",
    ItemProjection,
    "account_move_line",
    "(company_id, account_id, date, id)"
);

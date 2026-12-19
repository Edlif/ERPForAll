// SPDX-License-Identifier: MIT OR Apache-2.0
//! Monthly transaction storage with a private, globally unique document key.
use crate::Transaction;
use erp_fields::{Error, Result};
use erp_registry::{ModelSpec, Registry};
use std::collections::BTreeSet;

/// Native model owners declare the business time column and any integrity objects
/// whose scope spans multiple months.
pub struct MonthlyTable {
    /// Technical model name.
    pub model: &'static str,
    /// Stored date or timestamp column.
    pub key: &'static str,
    /// Additional columns required for cross-month constraints.
    pub columns: &'static [&'static str],
    /// Global unique or exclusion index names on the key table.
    pub globals: &'static [&'static str],
}

/// Transaction storage declarations from linked addons.
#[linkme::distributed_slice]
pub static MONTHLY_TABLES: [MonthlyTable];

pub(crate) fn declaration(spec: &ModelSpec) -> Option<&'static MonthlyTable> {
    MONTHLY_TABLES.iter().find(|entry| entry.model == spec.name)
}

pub(crate) async fn existing(
    tx: &mut Transaction,
    registry: &Registry,
) -> Result<BTreeSet<String>> {
    let names: Vec<_> = registry
        .models()
        .iter()
        .filter(|m| declaration(m).is_some())
        .map(|m| m.table.as_str())
        .collect();
    if names.is_empty() {
        return Ok(BTreeSet::new());
    }
    let rows = tx
        .query(
            "SELECT c.relname::text, pg_get_partkeydef(c.oid),
                to_regclass(format('erp_keys.%I',c.relname)) IS NOT NULL AND
                (SELECT count(*)=3 FROM pg_trigger WHERE tgrelid=c.oid AND tgenabled='O'
                  AND tgname IN ('erp_global_key','00_global_key','erp_clear_keys'))
         FROM pg_class c WHERE c.relnamespace='public'::regnamespace
         AND c.relkind='p' AND c.relname::text=ANY($1::text[])",
            &[&names],
        )
        .await?;
    let mut found = BTreeSet::new();
    for row in rows {
        let table: String = row.get(0);
        let entry = registry
            .models()
            .iter()
            .find(|m| m.table == table)
            .and_then(declaration)
            .ok_or_else(|| Error::programming("Unknown monthly table"))?;
        if !row.get::<_, bool>(2) || row.get::<_, String>(1) != format!("RANGE ({})", entry.key) {
            return Err(Error::programming(format!(
                "Invalid monthly storage for {table}"
            )));
        }
        for index in entry.globals {
            if tx.query("SELECT 1 FROM pg_index WHERE indrelid=to_regclass(format('erp_keys.%I',$1::text))
                AND indexrelid=to_regclass(format('erp_keys.%I',$2::text)) AND indisvalid
                AND (indisunique OR indisexclusion)", &[&table,index]).await?.is_empty() {
                return Err(Error::programming(format!("Missing global key {index}")));
            }
        }
        found.insert(table);
    }
    Ok(found)
}

pub(crate) async fn provision(tx: &mut Transaction, specs: &[&ModelSpec]) -> Result<()> {
    let mut installed = false;
    for spec in specs {
        let Some(entry) = declaration(spec) else {
            continue;
        };
        if !installed {
            tx.batch(include_str!("monthly.sql")).await?;
            installed = true;
        }
        tx.query(
            "SELECT erp_keys.convert($1,$2,$3,$4)",
            &[&spec.table, &entry.key, &entry.columns, &entry.globals],
        )
        .await?;
    }
    Ok(())
}

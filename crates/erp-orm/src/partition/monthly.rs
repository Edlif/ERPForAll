// SPDX-License-Identifier: MIT OR Apache-2.0
//! Monthly transaction storage with a private, globally unique document key.
use crate::Transaction;
use erp_fields::{Error, FieldType, Result};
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

/// Produce one reviewable migration statement without changing the database.
/// Run it as the owner after loading the matching monthly SQL in an offline transaction.
///
/// # Errors
/// Reject absent or ambiguous declarations, non-stored time keys, missing integrity
/// columns and models already using the leaf partition retention policy.
pub fn monthly_migration_sql(registry: &Registry, model: &str) -> Result<String> {
    let spec = registry
        .model(model)
        .ok_or_else(|| Error::validation(format!("Unknown model {model}")))?;
    let mut entries = MONTHLY_TABLES.iter().filter(|entry| entry.model == model);
    let entry = entries
        .next()
        .ok_or_else(|| Error::validation(format!("No monthly storage declaration for {model}")))?;
    if entries.next().is_some() || spec.partition.is_some() {
        return Err(Error::validation(format!(
            "Conflicting partition declarations for {model}"
        )));
    }
    if !spec.field(entry.key).is_some_and(|field| {
        field.store && matches!(field.ty, FieldType::Date | FieldType::Datetime)
    }) || entry
        .columns
        .iter()
        .any(|column| !spec.field(column).is_some_and(|f| f.store))
    {
        return Err(Error::validation(format!(
            "Invalid monthly storage fields for {model}"
        )));
    }
    let array = |values: &[&str]| {
        let items = values
            .iter()
            .map(|v| erp_sql::literal(v))
            .collect::<Vec<_>>()
            .join(", ");
        format!("ARRAY[{items}]::text[]")
    };
    Ok(format!(
        "SELECT erp_keys.convert({}, {}, {}, {});",
        erp_sql::literal(&spec.table),
        erp_sql::literal(entry.key),
        array(entry.columns),
        array(entry.globals)
    ))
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
                EXISTS (SELECT FROM pg_constraint k
                  WHERE k.conrelid=to_regclass(format('erp_keys.%I',c.relname))
                  AND k.contype='p' AND pg_get_constraintdef(k.oid)='PRIMARY KEY (id)') AND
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

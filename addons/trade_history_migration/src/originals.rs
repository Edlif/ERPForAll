// SPDX-License-Identifier: MIT OR Apache-2.0
//! Batch and lock the import identities of the original document and its lines.
use erp_sdk::prelude::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn alias(value: &str) -> Result<&str> {
    value
        .strip_prefix("__import__.")
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 240
                && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .ok_or_else(|| {
            Error::validation("Every staged document and line requires its own import identity.")
        })
}

pub(super) fn exact_ids(records: &Records, requested: impl Iterator<Item = i64>) -> Result<()> {
    let ids: BTreeSet<_> = requested.collect();
    if ids.len() != records.len() || records.ids().into_iter().collect::<BTreeSet<_>>() != ids {
        return Err(Error::validation(
            "The original mapping must cover every staged member exactly once.",
        ));
    }
    Ok(())
}

pub(super) struct OriginalIds(BTreeMap<(String, String), i64>);

impl OriginalIds {
    pub(super) async fn load(tx: &mut Transaction, names: &[String]) -> Result<Self> {
        let rows = tx.query("SELECT model, name, res_id::bigint FROM ir_model_data WHERE module='__import__' AND name=ANY($1) ORDER BY id FOR SHARE", &[&names]).await?;
        Ok(Self(
            rows.iter()
                .map(|r| ((r.get(0), r.get(1)), r.get(2)))
                .collect(),
        ))
    }

    pub(super) fn get(&self, model: &str, name: &str) -> Result<i64> {
        self.0
            .get(&(model.to_owned(), name.to_owned()))
            .copied()
            .ok_or_else(|| {
                Error::validation("An import identity does not match its original model.")
            })
    }
}

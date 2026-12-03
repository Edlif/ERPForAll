// SPDX-License-Identifier: MIT OR Apache-2.0
//! Resolve authenticated business selections against imported external entry and subledger IDs.

use erp_sdk::{Operation, prelude::*};
use std::collections::BTreeSet;

pub(crate) async fn resolve_and_lock(
    tx: &mut Transaction,
    owners: &Records,
    model: &str,
    refs: &[String],
    move_refs: &[String],
) -> Result<(Vec<i64>, Vec<i64>)> {
    let count = owners.ids().len();
    if !(1..=200).contains(&count) || refs.len() != count || move_refs.len() != count {
        return Err(Error::validation(
            "Supply one pair of external IDs per selected record, up to 200.",
        ));
    }
    for aliases in [refs, move_refs] {
        if aliases.iter().collect::<BTreeSet<_>>().len() != count
            || aliases.iter().any(|r| {
                !r.split_once('.')
                    .is_some_and(|(m, n)| !m.is_empty() && !n.is_empty() && r.len() <= 512)
            })
        {
            return Err(Error::validation(
                "Each adoption needs a distinct qualified external ID.",
            ));
        }
    }
    let rows = tx.query(
        "SELECT o.res_id::int8, m.res_id::int8 FROM unnest($1::text[], $2::text[]) WITH ORDINALITY e(owner_ref,move_ref,ordinal)
         JOIN ir_model_data o ON o.module=split_part(e.owner_ref,'.',1) AND o.name=substr(e.owner_ref,strpos(e.owner_ref,'.')+1) AND o.model=$3
         JOIN ir_model_data m ON m.module=split_part(e.move_ref,'.',1) AND m.name=substr(e.move_ref,strpos(e.move_ref,'.')+1) AND m.model='account.move'
         ORDER BY e.ordinal FOR SHARE OF o,m", &[&refs, &move_refs, &model]).await?;
    let mut ids = Vec::with_capacity(count);
    let mut mids = Vec::with_capacity(count);
    for row in rows {
        ids.push(
            row.try_get::<_, i64>(0)
                .map_err(|e| Error::db(e.to_string()))?,
        );
        mids.push(
            row.try_get::<_, i64>(1)
                .map_err(|e| Error::db(e.to_string()))?,
        );
    }
    if mids.len() != count
        || mids.iter().collect::<BTreeSet<_>>().len() != count
        || ids.iter().copied().collect::<BTreeSet<_>>() != owners.ids().into_iter().collect()
    {
        return Err(Error::validation(
            "External IDs must resolve to this exact selection and distinct existing entries.",
        ));
    }
    owners
        .env()
        .records("account.move")?
        .browse(mids.iter().copied())?
        .check_access(tx, Operation::Read)
        .await?;
    tx.query(
        "SELECT id FROM account_move WHERE id=ANY($1) ORDER BY id FOR UPDATE",
        &[&mids],
    )
    .await?;
    Ok((ids, mids))
}

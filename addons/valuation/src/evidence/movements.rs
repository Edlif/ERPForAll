// SPDX-License-Identifier: MIT OR Apache-2.0
//! Direct navigation through the inventory cost ledger. Moves, transfers and journal entries use the same visible
//! distributions and count distinct readable documents, including postings from multiple books.
use super::Voucher;
use erp_addon_account::smart_buttons::{journal_entry_views, the_one, window};
use erp_addon_stock::{StockMove, StockPicking};
use erp_sdk::{Load, Operation, prelude::*, serde_json::json};
use std::collections::{BTreeMap, BTreeSet};

const ACCOUNTING: &str = "account.group_account_readonly";

#[extend(StockMove, addon = "valuation")]
struct MoveEvidence {
    #[field(
        one2many,
        comodel = "stock.cost.distribution",
        inverse_name = "move_id",
        readonly = true,
        groups = "account.group_account_readonly"
    )]
    valuation_distribution_ids: Vec<RecId>,
    #[field(
        integer,
        compute = "_valuation_journal_count",
        groups = "account.group_account_readonly"
    )]
    valuation_journal_count: i32,
}

#[extend(StockPicking, addon = "valuation")]
struct TransferEvidence {
    #[field(
        integer,
        compute = "_valuation_journal_count",
        groups = "account.group_account_readonly"
    )]
    valuation_journal_count: i32,
}

#[extend(Voucher, addon = "valuation")]
struct JournalEvidence {
    #[field(
        one2many,
        comodel = "stock.cost.distribution",
        inverse_name = "account_move_id",
        readonly = true,
        groups = "account.group_account_readonly"
    )]
    valuation_distribution_ids: Vec<RecId>,
    #[field(
        integer,
        compute = "_valued_stock_move_count",
        groups = "account.group_account_readonly"
    )]
    valued_stock_move_count: i32,
}

#[derive(Clone, Copy)]
enum Route {
    MoveJournals,
    TransferJournals,
    JournalMoves,
}

impl Route {
    fn link(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Self::MoveJournals | Self::TransferJournals => {
                ("move_id", "account_move_id", "account.move")
            }
            Self::JournalMoves => ("account_move_id", "move_id", "stock.move"),
        }
    }
}

type Links = BTreeMap<i64, BTreeSet<i64>>;

async fn readable_links(records: &Records, tx: &mut Transaction, route: Route) -> Result<Links> {
    let env = records.env();
    if !tx.has_group(env, ACCOUNTING).await? {
        return Err(Error::access(
            "Accounting access is required to open stock valuation evidence.",
        ));
    }
    let ids = records.ids();
    if ids.is_empty() {
        return Ok(Links::new());
    }
    if matches!(route, Route::TransferJournals) {
        let moves = env
            .records("stock.move")?
            .search(tx, &Domain::from_json(&json!([["picking_id", "in", ids]]))?)
            .await?;
        let rows = moves
            .read_with(tx, &["id", "picking_id"], Load::Raw)
            .await?;
        let mut transfers = BTreeMap::new();
        for row in rows {
            let (Some(Value::Int(movement)), Some(Value::Int(transfer))) =
                (row.get("id"), row.get("picking_id"))
            else {
                return Err(Error::invariant("A transfer move is missing its document."));
            };
            transfers.insert(*movement, *transfer);
        }
        let journals = posted_links(env, tx, &moves.ids(), Route::MoveJournals).await?;
        return Ok(journals_by_transfer(&transfers, journals));
    }
    posted_links(env, tx, &ids, route).await
}

fn journals_by_transfer(transfers: &BTreeMap<i64, i64>, journals: Links) -> Links {
    let mut result = Links::new();
    for (movement, ids) in journals {
        if let Some(transfer) = transfers.get(&movement) {
            result.entry(*transfer).or_default().extend(ids);
        }
    }
    result
}

async fn posted_links(env: &Env, tx: &mut Transaction, ids: &[i64], route: Route) -> Result<Links> {
    if ids.is_empty() {
        return Ok(Links::new());
    }
    let (source, target, model) = route.link();
    let domain = Domain::from_json(&json!([
        [source, "in", ids],
        ["move_id", "!=", false],
        ["account_move_id.state", "=", "posted"]
    ]))?;
    let rows = env
        .records("stock.cost.distribution")?
        ._read_group(
            tx,
            ReadGroup::new(domain)
                .groupby([source, target])
                .aggregates(["id:count"]),
        )
        .await?;
    let mut pairs = Vec::new();
    let mut candidates = BTreeSet::new();
    for row in rows.rows() {
        let (Some(source), Some(target)) = (
            row.first().and_then(GroupValue::record_id),
            row.get(1).and_then(GroupValue::record_id),
        ) else {
            return Err(Error::invariant(
                "A posted valuation link is missing a document.",
            ));
        };
        pairs.push((source.get(), target.get()));
        candidates.insert(target.get());
    }
    let readable: BTreeSet<_> = env
        .records(model)?
        .browse(candidates)?
        .filtered_access(tx, Operation::Read)
        .await?
        .ids()
        .into_iter()
        .collect();
    Ok(visible_pairs(pairs, &readable))
}

fn visible_pairs(pairs: Vec<(i64, i64)>, readable: &BTreeSet<i64>) -> Links {
    let mut links = Links::new();
    for (source, target) in pairs {
        if readable.contains(&target) {
            links.entry(source).or_default().insert(target);
        }
    }
    links
}

async fn counts(records: &Records, tx: &mut Transaction, route: Route) -> Result<Vec<i32>> {
    let links = readable_links(records, tx, route).await?;
    records
        .rec_ids()
        .iter()
        .map(|id| {
            let count = id
                .as_real()
                .or(id.origin())
                .and_then(|id| links.get(&id.get()))
                .map_or(0, BTreeSet::len);
            i32::try_from(count)
                .map_err(|_| Error::validation("Valuation document count overflow."))
        })
        .collect()
}

async fn open(records: &Records, tx: &mut Transaction, route: Route) -> Result<Value> {
    let id = the_one(records, tx).await?;
    let targets = readable_links(records, tx, route)
        .await?
        .remove(&id)
        .unwrap_or_default();
    let (name, views) = match route {
        Route::MoveJournals | Route::TransferJournals => {
            ("Jurnal Valuasi", journal_entry_views(tx).await?)
        }
        Route::JournalMoves => ("Mutasi Stok", Vec::new()),
    };
    Ok(window(
        name,
        route.link().2,
        views,
        targets.into_iter().collect(),
    ))
}

#[methods(StockMove, addon = "valuation")]
impl MoveEvidence {
    #[compute(depends = ["valuation_distribution_ids.account_move_id.state"], depends_context = ["uid", "allowed_company_ids"])]
    async fn _valuation_journal_count(
        this: &RecordSet<StockMove>,
        tx: &mut Transaction,
        out: &mut Assign<'_, StockMove>,
    ) -> Result<()> {
        for (i, count) in counts(this.as_records(), tx, Route::MoveJournals)
            .await?
            .into_iter()
            .enumerate()
        {
            out.set(i, Self::VALUATION_JOURNAL_COUNT, count)?;
        }
        Ok(())
    }

    #[method]
    #[rpc(effect = read)]
    async fn action_open_valuation_journals(
        this: &RecordSet<StockMove>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        open(this.as_records(), tx, Route::MoveJournals).await
    }
}

#[methods(StockPicking, addon = "valuation")]
impl TransferEvidence {
    #[compute(depends = ["move_ids.valuation_distribution_ids.account_move_id.state"], depends_context = ["uid", "allowed_company_ids"])]
    async fn _valuation_journal_count(
        this: &RecordSet<StockPicking>,
        tx: &mut Transaction,
        out: &mut Assign<'_, StockPicking>,
    ) -> Result<()> {
        for (i, count) in counts(this.as_records(), tx, Route::TransferJournals)
            .await?
            .into_iter()
            .enumerate()
        {
            out.set(i, Self::VALUATION_JOURNAL_COUNT, count)?;
        }
        Ok(())
    }

    #[method]
    #[rpc(effect = read)]
    async fn action_open_valuation_journals(
        this: &RecordSet<StockPicking>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        open(this.as_records(), tx, Route::TransferJournals).await
    }
}

#[methods(Voucher, addon = "valuation")]
impl JournalEvidence {
    #[compute(depends = ["state", "valuation_distribution_ids.move_id"], depends_context = ["uid", "allowed_company_ids"])]
    async fn _valued_stock_move_count(
        this: &RecordSet<Voucher>,
        tx: &mut Transaction,
        out: &mut Assign<'_, Voucher>,
    ) -> Result<()> {
        for (i, count) in counts(this.as_records(), tx, Route::JournalMoves)
            .await?
            .into_iter()
            .enumerate()
        {
            out.set(i, Self::VALUED_STOCK_MOVE_COUNT, count)?;
        }
        Ok(())
    }

    #[method]
    #[rpc(effect = read)]
    async fn action_open_valued_stock_moves(
        this: &RecordSet<Voucher>,
        tx: &mut Transaction,
    ) -> Result<Value> {
        open(this.as_records(), tx, Route::JournalMoves).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_counts_distinct_journals_across_its_own_moves() {
        let transfers = BTreeMap::from([(54, 34), (55, 34), (56, 35), (57, 36)]);
        let journals = Links::from([
            (54, BTreeSet::from([53, 70])),
            (55, BTreeSet::from([53, 71])),
            (56, BTreeSet::from([82])),
        ]);
        assert_eq!(
            journals_by_transfer(&transfers, journals),
            Links::from([
                (34, BTreeSet::from([53, 70, 71])),
                (35, BTreeSet::from([82]))
            ])
        );
    }

    #[test]
    fn valuation_links_count_visible_documents_once_per_source() {
        let found = visible_pairs(
            vec![(54, 53), (54, 53), (54, 72), (54, 85), (56, 53), (57, 85)],
            &BTreeSet::from([53, 72]),
        );
        assert_eq!(
            found,
            BTreeMap::from([(54, BTreeSet::from([53, 72])), (56, BTreeSet::from([53]))])
        );
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
//! Allocate posted inventory or WIP debits across products. Book/account and source-line
//! reservations serialize allocations from concurrent approvals on different products.
use super::db;
use crate::accounting_evidence::EngineRow;
use erp_sdk::prelude::*;

#[model(name="stock.cost.opening.claim",description="Inventory Source Debit Allocations",log_access=false,inherit=[EngineRow],
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    constraints=[("_line","UNIQUE(book_id,line_id)","A journal line has a single allocation balance in each inventory book."),("_used","CHECK (used_value>=0)","Opening allocation must be nonnegative.")])]
struct OpeningClaim {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.move.line",
        required = true,
        ondelete = "restrict"
    )]
    line_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "stock.posting.book",
        required = true,
        ondelete = "restrict"
    )]
    book_id: Option<RecId>,
    #[field(float, digits = 0, required = true)]
    used_value: Decimal,
}

/// Reversing a historical journal and allocating its debit to cost must see one another.
/// A row write makes an overlapping frozen PostgreSQL snapshot abort and retry safely.
#[model(name="stock.cost.source.fence",description="Inventory Source Entry Lock",log_access=false,inherit=[EngineRow],
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    constraints=[("_move","UNIQUE(move_id)","Each source journal has one inventory allocation lock.")])]
struct SourceFence {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.move",
        required = true,
        ondelete = "cascade"
    )]
    move_id: Option<RecId>,
}

pub(crate) async fn fence_gl_sources(tx: &mut Transaction, moves: &[i64]) -> Result<()> {
    tx.execute(
        "INSERT INTO stock_cost_source_fence(company_id,move_id)
        SELECT company_id,id FROM account_move WHERE id=ANY($1) ORDER BY id
        ON CONFLICT(move_id) DO UPDATE SET company_id=excluded.company_id",
        &[&moves],
    )
    .await?;
    Ok(())
}

/// The account-level claim serial protects the reconciliation across different debit lines and
/// products, including transactions which began with a repeatable-read snapshot.
#[model(name="stock.cost.opening.control",description="Inventory Opening Account Control",log_access=false,inherit=[EngineRow],
    company_access=direct(field="company_id",branch="exact",empty="deny"),
    constraints=[("_account","UNIQUE(book_id,account_id)","Each inventory book has one opening control per account.")])]
struct OpeningControl {
    #[field(
        many2one,
        comodel = "res.company",
        required = true,
        ondelete = "restrict"
    )]
    company_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "stock.posting.book",
        required = true,
        ondelete = "restrict"
    )]
    book_id: Option<RecId>,
    #[field(
        many2one,
        comodel = "account.account",
        required = true,
        ondelete = "restrict"
    )]
    account_id: Option<RecId>,
    #[field(float, digits = 0, required = true)]
    claimed_value: Decimal,
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(super) enum Purpose {
    Cutover,
    Conversion,
}

fn validate_claim(value: Decimal, debit: Decimal, available: Decimal) -> Result<()> {
    if value <= Decimal::ZERO || value > debit || value > available {
        return Err(Error::validation(format!(
            "The allocation must be positive and within the original debit of {debit} and the remaining balance of {available}."
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn claim(
    env: &Env,
    tx: &mut Transaction,
    pool: super::allowance::Pool,
    asset: i64,
    date: Date,
    line: i64,
    value: Decimal,
    purpose: Purpose,
) -> Result<()> {
    use erp_sdk::Operation;
    let (company, book) = (pool.company, pool.book);
    env.records("account.move.line")?
        .browse([line])?
        .check_access(tx, Operation::Read)
        .await?;
    let source = tx
        .query(
            "SELECT move_id FROM account_move_line WHERE id=$1",
            &[&line],
        )
        .await?;
    let source = source
        .first()
        .ok_or_else(|| Error::missing("Source journal item no longer exists."))?;
    fence_gl_sources(tx, &[source.try_get(0).map_err(db)?]).await?;
    tx.execute("INSERT INTO stock_cost_opening_control(company_id,book_id,account_id,claimed_value) VALUES($1,$2,$3,$4)
        ON CONFLICT(book_id,account_id) DO UPDATE SET claimed_value=stock_cost_opening_control.claimed_value+excluded.claimed_value",&[&company,&book,&asset,&value]).await?;
    let cutover = purpose == Purpose::Cutover;
    let rows=tx.query("SELECT l.balance,b.effective_from,b.purpose FROM account_move_line l JOIN account_move m ON m.id=l.move_id JOIN stock_posting_book b ON b.id=$2 AND b.company_id=m.company_id
        WHERE l.id=$1 AND l.account_id=$3 AND m.company_id=$4 AND m.state='posted' AND m.date<=$5 AND l.balance>0 AND l.analytic_reversal_line_id IS NULL AND (b.purpose='primary' OR (NOT $6::boolean AND b.purpose='shadow'))
          AND NOT EXISTS(SELECT 1 FROM account_move_line rev JOIN account_move rev_doc ON rev_doc.id=rev.move_id WHERE rev.analytic_reversal_line_id=l.id AND rev_doc.state IN ('draft','posted'))
          AND NOT EXISTS(SELECT 1 FROM stock_cost_publication e WHERE e.account_move_id=m.id)
          AND NOT EXISTS(SELECT 1 FROM stock_cost_distribution d WHERE d.account_move_id=m.id)
        FOR SHARE OF l,m",&[&line,&book,&asset,&company,&date,&cutover]).await?;
    let row=rows.first().ok_or_else(||Error::validation("Select an unreversed, posted debit from this company in the corresponding inventory control or WIP account, dated on or before the allocation."))?;
    let balance: Decimal = row.try_get(0).map_err(db)?;
    if cutover && date != row.try_get::<_, Date>(1).map_err(db)? {
        return Err(Error::validation(
            "Import the initial subledger on the effective date of the primary book.",
        ));
    }
    let primary = row.try_get::<_, &str>(2).map_err(db)? == "primary";
    let available = if primary {
        let query=tx.query("SELECT
            COALESCE((SELECT SUM(l.balance) FROM account_move_line l JOIN account_move m ON m.id=l.move_id WHERE m.company_id=$1 AND m.state='posted' AND m.date<=$2 AND l.account_id=$3),0)
            -CASE WHEN $5 THEN COALESCE((SELECT SUM(d.value) FROM stock_cost_distribution d WHERE d.company_id=$1 AND d.book_id=$4 AND d.asset_account_id=$3 AND d.recognition_date<=$2),0) ELSE 0 END",
            &[&company,&date,&asset,&book,&cutover]).await?;
        query[0].try_get(0).map_err(db)?
    } else {
        // A management book tracks its own allocation of the actual source expense. Primary
        // book credits may already have cleared the corresponding GL balance.
        balance
    };
    validate_claim(value, balance, available)?;
    if tx.execute("INSERT INTO stock_cost_opening_claim(company_id,book_id,line_id,used_value) VALUES($1,$2,$3,$4)
        ON CONFLICT(book_id,line_id) DO UPDATE SET used_value=stock_cost_opening_claim.used_value+excluded.used_value
        WHERE stock_cost_opening_claim.used_value+excluded.used_value<=$5",&[&company,&book,&line,&value,&balance]).await?!=1 {
        return Err(Error::validation("Other inventory allocations already used the remaining amount on this journal line."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn capitalized_wip_must_fit_the_posted_source_and_unabsorbed_gl_balance() {
        let d = Decimal::from;
        assert!(validate_claim(d(90), d(100), d(90)).is_ok());
        assert!(validate_claim(d(91), d(100), d(90)).is_err());
        assert!(validate_claim(d(101), d(100), d(150)).is_err());
        assert!(validate_claim(d(0), d(100), d(100)).is_err());
    }
}

// SPDX-License-Identifier: MIT OR Apache-2.0
//! What is usual for a posted line: the lines of the past months that are comparable with it, in
//! one statement for all entries of a step. It returns facts; `rules` judges them.

use std::sync::LazyLock;

use erp_sdk::Row;
use erp_sdk::prelude::*;

use crate::db;
use crate::rules::{AccountFacts, AmountFacts, MIN_HISTORY, Match};
use crate::scan::Company;
use crate::store::TAKEN_BACK;

/// How far back lines count as history: a year, and the entry that comes once a year.
const HISTORY_DAYS: i32 = 400;

/// Two values within 10% of each other: `ln(1.1)`, rounded at the sixth decimal.
const NEAR: &str = "0.0953105";

/// The comparable lines among those that meet `condition`, one row for each line a person entered:
/// a vendor bill line that posting divided over dimensions counts once, with the amount of its
/// parts. Left out are corrections (reversals, price-only credits, lines against the direction of
/// their document), closing entries and payments. So are entries that were taken back in full: a
/// mistake that somebody undid must not make the next one look usual, whether the check had found
/// it or not. The marks a person sets on a line (storno, the asset it belongs to) leave nothing
/// out: they would turn the check off. `units` is the quantity in the reference unit less the
/// discount, so that the balance divided by it is a price before discount; it is 1 for a line that
/// is compared by its amount.
fn comparable(condition: &str) -> String {
    format!(
        "SELECT l.id AS line, l.move_id, l.date, m.move_type, l.journal_id, \
                p.commercial_partner_id AS partner_id, l.account_id, l.product_id, t.family, \
                b.balance, \
                CASE WHEN t.family = 'entry' OR l.product_id IS NULL THEN 1 \
                     WHEN COALESCE(l.discount, 0) < 100 \
                     THEN NULLIF(abs(l.quantity) * COALESCE(u.factor, 1) \
                                 * (1 - COALESCE(l.discount, 0) / 100), 0) END AS units \
         FROM account_move_line l \
         JOIN account_move m ON m.id = l.move_id AND m.date = l.date \
         JOIN account_journal j ON j.id = l.journal_id \
         LEFT JOIN res_partner p ON p.id = l.partner_id \
         LEFT JOIN uom_uom u ON u.id = l.product_uom_id \
         CROSS JOIN LATERAL (SELECT CASE WHEN m.move_type = 'entry' THEN 'entry' \
                WHEN m.move_type LIKE 'out%' THEN 'sale' ELSE 'purchase' END AS family) t \
         CROSS JOIN LATERAL (SELECT CASE WHEN l.bill_commercial_only \
                THEN (SELECT sum(g.balance) FROM account_move_line g \
                      WHERE g.bill_source_line_id = l.id AND g.date = l.date) \
                ELSE l.balance END AS balance) b \
         WHERE l.company_id = $1 AND l.parent_state = 'posted' AND l.display_type = 'product' \
           AND l.journal_id <> ALL($5::int8[]) \
           AND NOT m.is_closing_entry AND NOT m.price_only_credit \
           AND m.full_reversal_of_id IS NULL AND m.id NOT IN (SELECT id FROM undone) \
           AND (m.move_type <> 'entry' OR j.type = 'general' AND m.origin_payment_id IS NULL) \
           AND CASE WHEN m.move_type = 'entry' THEN b.balance <> 0 \
                    WHEN m.move_type IN ('out_invoice', 'in_refund', 'out_receipt') \
                    THEN b.balance < 0 ELSE b.balance > 0 END \
           AND {condition}"
    )
}

/// The entries with a finding of `kind` in one of the `states`.
pub(crate) fn doubted(kind: &str, states: &str) -> String {
    format!(
        "(SELECT e.move_id FROM account_exception e \
          WHERE e.company_id = $1 AND e.kind = '{kind}' AND e.state IN ({states}))"
    )
}

/// Comparable `lines` with the value that is compared and the two groups they are compared in:
/// `alike` for the value, `context` for the account.
fn grouped(lines: &str) -> String {
    let (amount, wrong, account) = (
        doubted("amount", "'open', 'corrected'"),
        doubted("amount", "'corrected'"),
        doubted("account", "'open', 'corrected'"),
    );
    format!(
        "SELECT x.*, (abs(balance) / units)::float8 AS value, \
                x.move_id IN {amount} AS doubtful, x.move_id IN {wrong} AS wrong, \
                x.move_id IN {account} AS misplaced, \
                CASE WHEN family = 'entry' AND partner_id IS NULL \
                     THEN 'e:' || journal_id || ':' || account_id || ':' || sign(balance)::int \
                     WHEN family = 'entry' OR product_id IS NULL \
                     THEN 'n:' || family || ':' || partner_id || ':' || account_id \
                     ELSE 'p:' || family || ':' || account_id || ':' || product_id \
                END COLLATE \"C\" AS alike, \
                CASE WHEN family = 'entry' THEN 'e:' || journal_id || ':' || partner_id \
                     WHEN product_id IS NULL THEN 'n:' || family || ':' || partner_id \
                     ELSE 'p:' || family || ':' || product_id END COLLATE \"C\" AS context \
         FROM ({lines}) x"
    )
}

/// The value at `rank` of the sorted array `values` once the sorted values `own`, all of them
/// among it, are taken out. A group is so sorted once for all entries it is compared with, and
/// each of them is still compared with the others only.
fn ranked(values: &str, own: &str, rank: &str) -> String {
    format!(
        "(SELECT ({values})[{rank} + k] FROM generate_series(0, cardinality({own})) k \
          WHERE k = cardinality({own}) OR ({own})[k + 1] > ({values})[{rank} + k] \
          ORDER BY k LIMIT 1)"
    )
}

/// The partners of `source`, and their contacts.
pub(crate) fn firms(source: &str) -> String {
    format!(
        "ANY(ARRAY(SELECT r.id FROM res_partner r \
             WHERE r.commercial_partner_id = ANY(ARRAY(SELECT partner_id FROM {source}))))"
    )
}

/// The facts of each line of the entries. The steps:
/// - `undone`: the entries that were taken back in full, read once for all lines. The table may be
///   divided by month, and a lookup for each line would then search every month.
/// - `checked`: the lines of the entries, with `own`, the values their entry adds to the group.
/// - `past`: the history of all of them, each part read from an index: by product, by the partner
///   of the document, and by account or journal for plain entries.
/// - `usual`: every group once, its values in order; for a product with and without the partner.
/// - `basis`: for each line the closest group with enough lines of other entries, and its median.
/// - `spread`, `amounts`: the distances from that median in order, and what `rules` needs of them.
/// - `uses`, `mine`, `main`: how often a context uses each account, less the lines of the entry
///   itself, and the account most used.
/// - `strange`, `same_partner`: the lines on another account than that, and whether their partner
///   has used it before.
///
/// Parameters: company, entries, first and last day of the history, journals left out, fewest
/// lines, ratio and share from which the rules look at a line, decimals of the currency. `$7` and
/// `$8` only save the work for lines that no rule can raise.
static FACTS: LazyLock<String> = LazyLock::new(|| {
    let candidates = grouped(&comparable(
        "l.move_id = ANY($2::int8[]) AND m.id = ANY($2::int8[])",
    ));
    let by_product = comparable(
        "l.date BETWEEN $3 AND $4 AND m.move_type <> 'entry' \
         AND l.product_id = ANY(ARRAY(SELECT product_id FROM checked WHERE family <> 'entry'))",
    );
    let by_partner = comparable(&format!(
        "l.date BETWEEN $3 AND $4 AND m.move_type <> 'entry' AND l.product_id IS NULL \
         AND m.partner_id = {}",
        firms("checked WHERE family <> 'entry' AND product_id IS NULL")
    ));
    let by_account = comparable(&format!(
        "l.date BETWEEN $3 AND $4 AND m.move_type = 'entry' \
         AND (l.account_id = ANY(ARRAY(SELECT account_id FROM checked WHERE family = 'entry')) \
              OR l.journal_id = ANY(ARRAY(SELECT journal_id FROM checked \
                                          WHERE family = 'entry' AND partner_id IS NOT NULL)) \
                 AND l.partner_id = {})",
        firms("checked WHERE family = 'entry'")
    ));
    let past = grouped(&format!(
        "{by_product} UNION ALL {by_partner} UNION ALL {by_account}"
    ));
    let same_partner = comparable(&format!(
        "l.date BETWEEN $3 AND $4 \
         AND l.account_id = ANY(ARRAY(SELECT account_id FROM strange)) AND l.partner_id = {}",
        firms("strange")
    ));
    let misplaced = doubted("account", "'open', 'corrected'");
    let median = ranked("u.sorted", "c.own", "(u.n + 1) / 2");
    let highest = ranked("u.sorted", "b.own", "b.n");
    let (lower, upper) = (
        ranked("s.away", "o.away", "(b.n + 1) / 2"),
        ranked("s.away", "o.away", "(b.n + 2) / 2"),
    );
    format!(
        "WITH undone AS MATERIALIZED ( \
           SELECT m.id FROM account_move m \
           WHERE m.company_id = $1 AND m.date >= $3 AND {TAKEN_BACK}), \
         checked AS MATERIALIZED ( \
           SELECT *, COALESCE(array_agg(value) \
                       FILTER (WHERE date BETWEEN $3 AND $4 AND NOT doubtful AND value IS NOT NULL) \
                       OVER (PARTITION BY move_id, alike ORDER BY value \
                             ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING), \
                     '{{}}') AS own \
           FROM ({candidates}) y), \
         past AS MATERIALIZED ({past}), \
         usual AS MATERIALIZED ( \
           SELECT row_number() OVER () AS id, alike, partner_id, GROUPING(partner_id) AS wide, \
                  array_agg(value ORDER BY value) FILTER (WHERE NOT doubtful) AS sorted, \
                  array_agg(value ORDER BY value) AS seen, \
                  array_agg(date ORDER BY value) AS dates, \
                  array_agg(move_id ORDER BY value) AS moves \
           FROM past WHERE value IS NOT NULL AND NOT wrong \
           GROUP BY GROUPING SETS ((alike, partner_id), (alike)) \
           HAVING count(*) FILTER (WHERE NOT doubtful) >= $6::int8), \
         basis AS MATERIALIZED ( \
           SELECT DISTINCT ON (c.line) c.line, c.move_id, c.date, c.alike, c.value, c.own, \
                  u.id, u.wide, u.n, {median} AS median \
           FROM checked c \
           JOIN LATERAL (SELECT *, cardinality(sorted) - cardinality(c.own) AS n FROM usual) u \
             ON u.alike = c.alike \
            AND (u.wide = 1 OR u.partner_id = c.partner_id AND c.alike LIKE 'p:%') \
           WHERE c.value IS NOT NULL AND u.n >= $6::int8 ORDER BY c.line, u.wide), \
         spread AS MATERIALIZED ( \
           SELECT id, median, (SELECT array_agg(d ORDER BY d) \
                               FROM unnest(u.sorted) v, abs(ln(v / median)) d) AS away \
           FROM (SELECT DISTINCT id, median FROM basis) b JOIN usual u USING (id)), \
         amounts AS MATERIALIZED ( \
           SELECT b.line, b.median AS usual, b.n::int8 AS count, \
                  CASE WHEN b.alike LIKE 'p:%' AND b.wide = 0 THEN 'partner_product' \
                       WHEN b.alike LIKE 'p:%' THEN 'product' \
                       WHEN b.alike LIKE 'n:%' THEN 'partner' ELSE 'journal' END AS basis, \
                  round(ln(b.value)::numeric, 6) AS log, \
                  round(ln(b.median)::numeric, 6) AS median, \
                  round(greatest(1.4826 * (1 + 5.0 / b.n) * ({lower} + {upper}) / 2, 0.10)::numeric, 6) \
                    AS sigma, \
                  o.ratio, round(b.value::numeric, 6) AS measure, \
                  round({highest}::numeric, 6) AS highest, \
                  CASE WHEN o.ratio >= $7::numeric OR o.ratio * $7::numeric <= 1 \
                       THEN (SELECT count(*) \
                             FROM unnest(u.seen, u.dates, u.moves) h(value, date, move_id) \
                             WHERE abs(ln(h.value / b.value)) <= {NEAR} \
                               AND (h.date, h.move_id) < (b.date, b.move_id)) \
                       ELSE 0 END AS precedents \
           FROM basis b JOIN usual u USING (id) JOIN spread s USING (id, median) \
           CROSS JOIN LATERAL (SELECT round((b.value / b.median)::numeric, 4) AS ratio, \
                ARRAY(SELECT d FROM unnest(b.own) v, abs(ln(v / b.median)) d ORDER BY d) AS away) o), \
         uses AS MATERIALIZED ( \
           SELECT context, account_id, count(*) AS n, array_agg(date) AS dates, \
                  array_agg(move_id) AS moves \
           FROM past WHERE context IS NOT NULL AND NOT misplaced GROUP BY context, account_id), \
         mine AS MATERIALIZED ( \
           SELECT move_id, context, account_id, \
                  count(*) FILTER (WHERE date BETWEEN $3 AND $4 AND NOT misplaced) AS n \
           FROM checked GROUP BY move_id, context, account_id), \
         main AS MATERIALIZED ( \
           SELECT DISTINCT ON (move_id, context) move_id, context, account_id, n, \
                  (sum(n) OVER (PARTITION BY move_id, context))::int8 AS total \
           FROM (SELECT c.move_id, context, u.account_id, u.n - COALESCE(mine.n, 0) AS n \
                 FROM (SELECT DISTINCT move_id, context FROM checked) c \
                 JOIN uses u USING (context) \
                 LEFT JOIN mine USING (move_id, context, account_id)) y \
           ORDER BY move_id, context, n DESC, account_id), \
         strange AS MATERIALIZED ( \
           SELECT c.line, c.context, c.partner_id, c.account_id, c.family, c.date, c.move_id, \
                  a.account_id AS usual_account_id, a.n AS usual, a.total, \
                  (SELECT count(*) FROM uses y, unnest(y.dates, y.moves) h(date, move_id) \
                   WHERE y.context = c.context AND y.account_id = c.account_id \
                     AND (h.date, h.move_id) < (c.date, c.move_id)) AS uses \
           FROM checked c JOIN main a ON a.move_id = c.move_id AND a.context = c.context \
           WHERE a.account_id <> c.account_id AND a.total >= $6::int8 \
             AND a.n >= $8::numeric * a.total), \
         same_partner AS MATERIALIZED ( \
           SELECT x.partner_id, x.account_id, x.family, x.date, x.move_id \
           FROM ({same_partner}) x WHERE x.move_id NOT IN {misplaced}) \
         SELECT c.line, c.move_id, c.move_type, c.journal_id, c.date, c.partner_id, c.account_id, \
                c.product_id, abs(c.balance) AS amount, \
                b.basis, b.count, b.log, b.median, b.sigma, b.ratio, b.measure, b.highest, \
                b.precedents, round(b.usual::numeric * c.units, $9::int4) AS expected, \
                k.accept_key, \
                EXISTS (SELECT 1 FROM account_exception e \
                        WHERE e.company_id = $1 AND e.kind = 'amount' AND e.state = 'valid' \
                          AND e.accept_key = k.accept_key \
                          AND abs(ln(NULLIF(e.measure, 0)::float8 / c.value)) <= {NEAR}) AS accepted, \
                a.usual_account_id, a.usual, a.total, a.uses, \
                split_part(a.context, ':', 1) = 'p' AS by_product, \
                EXISTS (SELECT 1 FROM same_partner h \
                        WHERE h.partner_id = a.partner_id AND h.account_id = a.account_id \
                          AND h.family = a.family \
                          AND (h.date, h.move_id) < (a.date, a.move_id)) AS known \
         FROM checked c \
         LEFT JOIN amounts b USING (line) \
         LEFT JOIN strange a USING (line) \
         CROSS JOIN LATERAL (SELECT CASE WHEN c.family = 'entry' \
                THEN 'e:' || c.journal_id || ':' || c.account_id || ':' || sign(c.balance)::int \
                ELSE c.alike END AS accept_key) k \
         WHERE b.line IS NOT NULL OR a.line IS NOT NULL \
         ORDER BY c.move_id, c.line"
    )
});

/// A posted line that has a history to be compared with.
pub(crate) struct Line {
    pub(crate) id: i64,
    pub(crate) move_id: i64,
    pub(crate) move_type: String,
    pub(crate) journal_id: i64,
    pub(crate) date: Date,
    /// The firm of the partner.
    pub(crate) partner_id: Option<i64>,
    pub(crate) account_id: i64,
    pub(crate) product_id: Option<i64>,
    /// In the company currency, without sign.
    pub(crate) amount: Decimal,
    pub(crate) usual_amount: Option<UsualAmount>,
    /// Only for a line on another account than the usual one.
    pub(crate) usual_account: Option<UsualAccount>,
}

pub(crate) struct UsualAmount {
    pub(crate) facts: AmountFacts,
    /// For the quantity and the discount of the line.
    pub(crate) amount: Decimal,
    /// What a reviewer accepts together with this line.
    pub(crate) accept_key: String,
}

pub(crate) struct UsualAccount {
    pub(crate) facts: AccountFacts,
    pub(crate) account_id: i64,
    /// Compared by product; else by partner.
    pub(crate) by_product: bool,
}

/// The first day of the history on `today`.
pub(crate) fn first_day(today: Date) -> Date {
    Date::from_days(today.days() - HISTORY_DAYS)
}

/// The comparable lines of `entries` for which something is usual, by entry and line.
pub(crate) async fn compare(
    tx: &mut Transaction,
    company: &Company,
    today: Date,
    entries: &[i64],
) -> Result<Vec<Line>> {
    // The statement is planned for the entries of this step: the plan for any values, which the
    // server would keep after five steps, reads the history four times slower. And it is not
    // compiled, as in the reports.
    tx.query(
        "SELECT set_config('plan_cache_mode', 'force_custom_plan', true), \
                set_config('jit', 'off', true)",
        &[],
    )
    .await?;
    tx.query(
        &FACTS,
        &[
            &company.id,
            &entries,
            &first_day(today),
            &today,
            &company.excluded_journals,
            &MIN_HISTORY,
            &company.limits.ratio,
            &company.limits.share,
            &company.decimals,
        ],
    )
    .await?
    .iter()
    .map(line)
    .collect()
}

fn line(row: &Row) -> Result<Line> {
    let amount: Decimal = row.try_get("amount").map_err(db)?;
    let basis: Option<&str> = row.try_get("basis").map_err(db)?;
    let usual_amount = match basis {
        None => None,
        Some(basis) => {
            let expected: Decimal = row.try_get("expected").map_err(db)?;
            Some(UsualAmount {
                facts: AmountFacts {
                    basis: match basis {
                        "partner_product" => Match::PartnerProduct,
                        "product" => Match::Product,
                        "partner" => Match::Partner,
                        _ => Match::Journal,
                    },
                    count: row.try_get("count").map_err(db)?,
                    log: row.try_get("log").map_err(db)?,
                    median: row.try_get("median").map_err(db)?,
                    sigma: row.try_get("sigma").map_err(db)?,
                    ratio: row.try_get("ratio").map_err(db)?,
                    measure: row.try_get("measure").map_err(db)?,
                    highest: row.try_get("highest").map_err(db)?,
                    precedents: row.try_get("precedents").map_err(db)?,
                    accepted: row.try_get("accepted").map_err(db)?,
                    impact: (amount - expected).abs(),
                },
                amount: expected,
                accept_key: row.try_get("accept_key").map_err(db)?,
            })
        }
    };
    let usual_account = match row.try_get("usual_account_id").map_err(db)? {
        None => None,
        Some(account_id) => Some(UsualAccount {
            facts: AccountFacts {
                count: row.try_get("total").map_err(db)?,
                usual: row.try_get("usual").map_err(db)?,
                uses: row.try_get("uses").map_err(db)?,
                known: row.try_get("known").map_err(db)?,
            },
            account_id,
            by_product: row.try_get("by_product").map_err(db)?,
        }),
    };
    Ok(Line {
        id: row.try_get("line").map_err(db)?,
        move_id: row.try_get("move_id").map_err(db)?,
        move_type: row.try_get("move_type").map_err(db)?,
        journal_id: row.try_get("journal_id").map_err(db)?,
        date: row.try_get("date").map_err(db)?,
        partner_id: row.try_get("partner_id").map_err(db)?,
        account_id: row.try_get("account_id").map_err(db)?,
        product_id: row.try_get("product_id").map_err(db)?,
        amount,
        usual_amount,
        usual_account,
    })
}

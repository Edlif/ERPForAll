-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Every expected installment must have its own ordinary, balanced depreciation entry.
SELECT m.id::bigint FROM unnest($2::bigint[],$3::date[],$4::numeric[],$5::text[])
    e(mid,day,amount,state)
JOIN account_asset a ON a.id=$1
JOIN account_move m ON m.id=e.mid AND m.company_id=a.company_id AND m.currency_id=a.currency_id
    AND m.journal_id=a.journal_id AND m.date=e.day AND m.state=e.state AND m.move_type='entry'
    AND m.origin_payment_id IS NULL
JOIN LATERAL (
    SELECT count(*)=2 AND count(*) FILTER (WHERE l.account_id=a.account_depreciation_expense_id
                AND l.balance=e.amount AND l.debit=e.amount AND l.credit=0)=1
        AND count(*) FILTER (WHERE l.account_id=a.account_depreciation_id
                AND l.balance=-e.amount AND l.credit=e.amount AND l.debit=0)=1
        AND bool_and(l.company_id=a.company_id AND l.currency_id=a.currency_id
                AND l.analytic_reversal_line_id IS NULL AND l.date=e.day AND l.amount_currency=l.balance AND l.asset_id IS NULL)
        AS valid FROM account_move_line l WHERE l.move_id=m.id
) items ON items.valid
WHERE NOT EXISTS (SELECT 1 FROM account_bank_statement_line b WHERE b.move_id=m.id)
AND NOT EXISTS (SELECT 1 FROM account_move_line original JOIN account_move_line reversal ON reversal.analytic_reversal_line_id=original.id WHERE original.move_id=m.id)
ORDER BY m.id

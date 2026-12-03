-- SPDX-License-Identifier: MIT OR Apache-2.0
SELECT p.id::bigint AS payment_id, m.id::bigint AS move_id, terms.clearing, adj.id::bigint AS adjustment_id,
       (p.move_id = m.id AND m.origin_payment_id = p.id
        AND p.history_adoption->>'payment_ref' = e.pr AND p.history_adoption->>'move_ref' = e.mr
        AND COALESCE(p.history_adoption->>'adjustment_ref','') = e.adj
        AND (p.history_adoption->>'adjustment_id')::bigint IS NOT DISTINCT FROM adj.id AND p.name = e.num AND p.history_adoption->>'original_number' = e.num) IS TRUE AS replay,
       (p.state = 'draft' AND p.move_id IS NULL AND p.history_adoption IS NULL AND p.batch_payment_id IS NULL
        AND m.state = 'posted' AND m.move_type = 'entry' AND m.origin_payment_id IS NULL
        AND j.type IN ('bank','cash','credit') AND j.company_id = p.company_id
        AND p.company_id = m.company_id AND p.journal_id = m.journal_id AND p.date = m.date
        AND m.currency_id = p.currency_id AND m.partner_id IN (p.partner_id, partner.commercial_partner_id)
        AND method.journal_id = j.id AND method_kind.payment_type = p.payment_type AND p.amount > 0
        AND p.destination_account_id <> terms.clearing AND d.account_type =
            CASE WHEN p.partner_type='customer' THEN 'asset_receivable' ELSE 'liability_payable' END
        AND ((e.adj='' AND x.items=2) OR
             (e.adj<>'' AND x.items=3 AND adj.move_id=m.id AND adj.account_id NOT IN (terms.clearing,p.destination_account_id)
              AND adj_amount.account_type IN ('expense','expense_other','expense_depreciation','expense_direct_cost','income','income_other')
              AND adj.amount_currency<>0 AND NOT COALESCE(adj_amount.reconcile,false)))
        AND x.amounts_balance AND x.currencies_match AND x.partners_match AND x.valid_items
        AND x.clearing_lines = 1 AND x.control_lines = 1
        AND NOT EXISTS (SELECT 1 FROM account_bank_statement_line b WHERE b.move_id=m.id)
        AND NOT EXISTS (SELECT 1 FROM account_payment other WHERE other.move_id=m.id)) IS TRUE AS fits
FROM unnest($1::bigint[],$2::bigint[],$3::text[],$4::text[],$5::text[],$6::text[]) e(pid,mid,pr,mr,num,adj)
JOIN account_payment p ON p.id=e.pid
JOIN account_move m ON m.id=e.mid
JOIN account_journal j ON j.id=p.journal_id
JOIN res_company c ON c.id=p.company_id
JOIN res_company root ON root.id=COALESCE(NULLIF(split_part(c.parent_path,'/',1),'')::bigint,c.id)
LEFT JOIN res_partner partner ON partner.id=p.partner_id
LEFT JOIN account_payment_method_line method ON method.id=p.payment_method_line_id
LEFT JOIN account_payment_method method_kind ON method_kind.id=method.payment_method_id
LEFT JOIN account_account d ON d.id=p.destination_account_id
LEFT JOIN ir_model_data alias ON e.adj<>'' AND alias.module=split_part(e.adj,'.',1)
      AND alias.name=substr(e.adj,strpos(e.adj,'.')+1) AND alias.model='account.move.line'
LEFT JOIN account_move_line adj ON adj.id=alias.res_id
LEFT JOIN account_account adj_amount ON adj_amount.id=adj.account_id
CROSS JOIN LATERAL (SELECT COALESCE(method.payment_account_id,root.transfer_account_id)::bigint AS clearing,
                           CASE WHEN p.payment_type='inbound' THEN p.amount ELSE -p.amount END AS signed) terms
CROSS JOIN LATERAL (
    SELECT count(*) AS items, sum(l.balance)=0 AND sum(l.amount_currency)=0 AS amounts_balance,
           bool_and(l.currency_id IS NOT DISTINCT FROM p.currency_id) AS currencies_match,
           bool_and(l.partner_id IS NOT DISTINCT FROM m.partner_id) AS partners_match,
           bool_and(l.company_id IS NOT DISTINCT FROM p.company_id AND l.date IS NOT DISTINCT FROM p.date
                    AND l.journal_id IS NOT DISTINCT FROM p.journal_id AND l.balance IS NOT NULL AND l.amount_currency IS NOT NULL
                    AND sign(l.balance)=sign(l.amount_currency)
                    AND (c.currency_id<>p.currency_id OR l.balance=l.amount_currency)) AS valid_items,
           count(*) FILTER (WHERE l.account_id=terms.clearing AND l.amount_currency=terms.signed) AS clearing_lines,
           count(*) FILTER (WHERE l.account_id=p.destination_account_id AND l.amount_currency=-terms.signed-COALESCE(adj.amount_currency,0) AND sign(l.amount_currency)=-sign(terms.signed)) AS control_lines
    FROM account_move_line l WHERE l.move_id=m.id
) x

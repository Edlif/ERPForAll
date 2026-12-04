SELECT l.id::bigint, l.account_id::bigint, r.tax_id::bigint, r.id::bigint, l.currency_id::bigint,
       input.item || jsonb_build_object('line_id', l.id, 'analytic', l.analytic_account_id,
                                         'distribution', l.analytic_distribution)
FROM jsonb_array_elements($2) AS input(item)
JOIN ir_model_data x ON x.model='account.move.line'
    AND x.module=split_part(input.item->>'line_ref','.',1)
    AND x.name=substr(input.item->>'line_ref',strpos(input.item->>'line_ref','.')+1)
JOIN account_move_line l ON l.id=x.res_id AND l.move_id=$1 AND l.display_type='tax'
JOIN account_move m ON m.id=l.move_id AND m.company_id=l.company_id AND m.currency_id=l.currency_id
JOIN res_company company ON company.id=m.company_id
JOIN account_account a ON a.id=l.account_id
JOIN account_tax_repartition_line r ON r.id=l.tax_repartition_line_id
JOIN account_tax t ON t.id=r.tax_id
WHERE r.repartition_type='tax' AND r.document_type=$3 AND r.company_id=t.company_id
  AND t.company_id=ANY(string_to_array(rtrim(company.parent_path,'/'),'/')::bigint[])
  AND EXISTS (SELECT 1 FROM account_account_res_company_rel owner WHERE owner.account_account_id=a.id
               AND owner.res_company_id=ANY(string_to_array(rtrim(company.parent_path,'/'),'/')::bigint[]))
  AND (m.issued_tax_items IS NOT NULL OR (a.active IS DISTINCT FROM false AND a.account_type NOT IN ('asset_receivable','liability_payable','off_balance')))
  AND r.id=(input.item->>'repartition_id')::bigint AND t.id=(input.item->>'tax_id')::bigint
  AND l.account_id=(input.item->>'account_id')::bigint AND l.currency_id=(input.item->>'currency_id')::bigint
  AND l.balance=(input.item->>'balance')::numeric AND l.amount_currency=(input.item->>'amount_currency')::numeric
  AND sign(l.amount_currency)=sign(l.balance) AND (m.currency_id<>company.currency_id OR l.amount_currency=l.balance)
ORDER BY l.id FOR UPDATE OF l FOR SHARE OF x,r,t,a

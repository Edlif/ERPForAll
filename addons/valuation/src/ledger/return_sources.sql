-- Use the original delivery's settled expense and the original purchase accrual for GRNI.
-- Subtract every prior partial return in the currency and unit of its original document.
SELECT d.id,
       abs(d.quantity) - COALESCE(ret.quantity, 0) AS available,
       abs(d.value) + COALESCE(revised.amount, 0) - COALESCE(ret.value, 0) AS remaining_value,
       abs(d.source_value) + COALESCE(revised.amount, 0) - COALESCE(ret.source_value, 0) AS remaining_source_value,
       d.asset_account_id, d.counterpart_account_id, d.grni_account_id, d.purchase_line_id,
       d.analytic_account_id, d.transaction_currency_id, d.exchange_rate, d.transaction_rounding,
       d.transaction_amount - COALESCE(ret.transaction_amount, 0) AS remaining_document_amount
  FROM stock_cost_distribution d
  LEFT JOIN LATERAL (
      SELECT SUM(s.amount) AS amount
        FROM stock_cost_issue_restatement s
       WHERE s.distribution_id = d.id AND d.event = 'delivery'
  ) revised ON TRUE
  LEFT JOIN LATERAL (
      SELECT SUM(a.quantity) AS quantity, SUM(a.value) AS value,
             SUM(a.source_value) AS source_value, SUM(a.transaction_amount) AS transaction_amount
        FROM stock_cost_allocation a
       WHERE a.source_id = d.id AND a.kind = 'return'
  ) ret ON TRUE
 WHERE d.move_id = $1 AND d.company_id = $2 AND d.book_id = $3 AND d.product_id = $4
   AND d.lot_id IS NOT DISTINCT FROM $5 AND d.event = $6
   AND d.cost_site_id IS NOT DISTINCT FROM $7 AND abs(d.quantity) > COALESCE(ret.quantity, 0)
 ORDER BY d.id

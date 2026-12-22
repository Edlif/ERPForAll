-- Billed returns stay assigned to their original invoice. Only unbilled returns consume free units.
-- Never offer the same outstanding delivered quantity on a second invoice.
SELECT d.id,d.lot_id,lot.name,d.counterpart_account_id,d.delivered_cogs_id,d.analytic_account_id,
       -d.quantity - COALESCE(r.qty,0) - COALESCE(c.qty,0) AS qty,
       -d.value + COALESCE(a.value,0) - COALESCE(r.value,0) - COALESCE(c.value,0) AS value
FROM stock_cost_distribution d
LEFT JOIN stock_lot lot ON lot.id=d.lot_id
LEFT JOIN LATERAL (
    SELECT sum(quantity-COALESCE(billed_quantity,0)) qty,sum(value-COALESCE(billed_value,0)) value FROM stock_cost_allocation
    WHERE source_id=d.id AND kind='return'
) r ON true
LEFT JOIN LATERAL (
    SELECT sum(amount) value FROM stock_cost_issue_restatement WHERE distribution_id=d.id
) a ON true
LEFT JOIN LATERAL (
    SELECT sum(quantity) qty,sum(value) value FROM stock_cost_sale_clearing
    WHERE distribution_id=d.id AND original_line_id IS NULL AND NOT retired
) c ON true
WHERE d.company_id=$1 AND d.book_id=$2 AND d.sale_root_move_id=$3
  AND d.event='delivery' AND d.delivered_cogs_id IS NOT NULL
ORDER BY d.recognition_date,d.id

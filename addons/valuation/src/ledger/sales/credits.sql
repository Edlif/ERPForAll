-- Each invoice can reverse only its own remaining, uncredited units. Actual deliveries
-- additionally require an unused return of the same distribution on or before this date.
-- The return credited interim at the cost of that day, so its credit note reverses this value.
-- Later corrections on the invoice item belong to the units that the customer kept.
WITH billed AS (
    SELECT distribution_id,lot_id,interim_id,cogs_id,analytic_account_id,
           sum(quantity) AS qty,sum(value) AS value,max(recognition_date) AS last_cost
    FROM stock_cost_sale_clearing
    WHERE company_id=$1 AND root_move_id=$2 AND NOT retired
      AND COALESCE(original_line_id,invoice_line_id)=$3
    GROUP BY distribution_id,lot_id,interim_id,cogs_id,analytic_account_id
    HAVING sum(quantity)>0
)
SELECT b.distribution_id,b.lot_id,l.name,b.qty,b.interim_id,b.cogs_id,b.analytic_account_id,b.last_cost,
       CASE WHEN b.distribution_id IS NULL THEN b.qty ELSE r.qty END AS source_qty,
       CASE WHEN b.distribution_id IS NULL THEN b.value ELSE r.value END AS source_value
FROM billed b LEFT JOIN stock_lot l ON l.id=b.lot_id
CROSS JOIN LATERAL (
    SELECT COALESCE(sum(x.qty),0) AS qty,COALESCE(sum(x.value),0) AS value
    FROM (
        SELECT a.billed_quantity AS qty,a.billed_value AS value FROM stock_cost_allocation a
        JOIN stock_cost_distribution d ON d.id=a.distribution_id
        JOIN stock_move m ON m.id=d.move_id AND m.picking_id=$5
        WHERE a.source_id=b.distribution_id AND a.kind='return' AND d.recognition_date <= $4
        UNION ALL
        SELECT c.quantity,c.value FROM stock_cost_sale_clearing c
        WHERE c.distribution_id=b.distribution_id AND c.return_id=$5 AND c.original_line_id IS NOT NULL AND NOT c.retired
    ) x
) r
WHERE (b.distribution_id IS NULL) = ($5::bigint IS NULL)
ORDER BY b.distribution_id NULLS LAST,b.lot_id

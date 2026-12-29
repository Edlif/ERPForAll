-- $1 is a delivery. One row for each invoice item with uncredited units, and the billed units that
-- the customer kept. A billed unit that came back is in stock again, also while its credit note is
-- pending. The order of a credit note and a cost correction therefore does not matter.
WITH kept AS (
    SELECT -d.quantity-COALESCE(r.qty,0) AS units,
           least(-d.quantity-COALESCE(r.qty,0),COALESCE(b.qty,0)-COALESCE(r.billed,0)) AS billed
    FROM stock_cost_distribution d
    LEFT JOIN LATERAL (
        SELECT sum(quantity) qty,sum(billed_quantity) billed FROM stock_cost_allocation
        WHERE source_id=d.id AND kind='return'
    ) r ON true
    LEFT JOIN LATERAL (
        SELECT sum(quantity) qty FROM stock_cost_sale_clearing
        WHERE distribution_id=d.id AND original_line_id IS NULL AND NOT retired
    ) b ON true
    WHERE d.id=$1
)
SELECT max(c.invoice_id) FILTER (WHERE c.original_line_id IS NULL),
       COALESCE(c.original_line_id,c.invoice_line_id),sum(c.quantity),k.units,k.billed
FROM stock_cost_sale_clearing c CROSS JOIN kept k
WHERE c.distribution_id=$1 AND NOT c.retired AND k.billed>0
GROUP BY COALESCE(c.original_line_id,c.invoice_line_id),k.units,k.billed
HAVING sum(c.quantity)>0
ORDER BY min(c.id)

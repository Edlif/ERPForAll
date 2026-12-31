-- $1 is a delivery. One row for each invoice item with billed units that the customer kept, and all
-- units that the customer kept. A billed unit that came back is in stock again, also while its credit
-- note is pending. The order of a credit note and a cost correction therefore does not matter.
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
), items AS (
    SELECT max(invoice_id) FILTER (WHERE original_line_id IS NULL) AS invoice,
           COALESCE(original_line_id,invoice_line_id) AS line,sum(quantity) AS units,min(id) AS posted
    FROM stock_cost_sale_clearing
    WHERE distribution_id=$1 AND NOT retired
    GROUP BY COALESCE(original_line_id,invoice_line_id)
), shares AS (
    -- Create Credit Note starts with the first invoice, see credit_limits.sql. The pending credits
    -- take its units first, so the kept units are those of the last invoices.
    SELECT i.invoice,i.line,i.posted,k.units,
           least(i.units,k.billed+i.units-sum(i.units) OVER (ORDER BY i.invoice DESC,i.line DESC)) AS qty
    FROM items i CROSS JOIN kept k
)
SELECT invoice,line,qty,units FROM shares WHERE qty>0 ORDER BY posted

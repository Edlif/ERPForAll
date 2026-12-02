SELECT b.purpose, b.effective_to, b.opening_reviewed, b.opening_id IS NOT NULL,
       EXISTS (
         SELECT 1 FROM stock_quant q JOIN stock_location l ON l.id=q.location_id
           JOIN product_product p ON p.id=q.product_id
           JOIN product_template t ON t.id=p.product_tmpl_id
          WHERE q.company_id=b.company_id AND t.is_storable
            AND (q.owner_id IS NULL OR q.owner_id=c.partner_id)
            AND l.usage IN ('internal','transit') AND q.quantity<>0
       ) AS opening_stock,
       EXISTS (
         SELECT 1 FROM stock_move_line l JOIN product_product p ON p.id=l.product_id
           JOIN product_template t ON t.id=p.product_tmpl_id
           JOIN stock_location src ON src.id=l.location_id
           JOIN stock_location dest ON dest.id=l.location_dest_id
          WHERE l.company_id=b.company_id AND t.is_storable
            AND l.membership='done' AND l.active AND l.quantity_product_uom>0
            AND (l.owner_id IS NULL OR l.owner_id=c.partner_id)
            AND ((src.usage IN ('internal','transit')) <> (dest.usage IN ('internal','transit')))
            AND l.done_at >= (b.effective_from::timestamp AT TIME ZONE COALESCE(NULLIF(c.tz,''),'UTC') AT TIME ZONE 'UTC')
       ) AS later_movements
  FROM stock_posting_book b JOIN res_company c ON c.id=b.company_id WHERE b.id=$1

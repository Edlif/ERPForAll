SELECT DISTINCT d.id
  FROM stock_cost_distribution d
  JOIN stock_posting_book b ON b.id = d.book_id AND b.purpose = 'primary'
  JOIN stock_move sm ON sm.id = d.move_id AND sm.company_id = d.company_id
  JOIN sale_stock_delivery_move_link k
    ON k.move_id = COALESCE(sm.backorder_root_move_id, sm.id) AND k.company_id = d.company_id
  JOIN sale_order_line l ON l.id = k.sale_line_id AND l.company_id = d.company_id
  JOIN sale_order o ON o.id = l.order_id AND o.company_id = d.company_id
  JOIN res_partner customer ON customer.id = o.partner_id
  JOIN res_company buyer
    ON buyer.partner_id IN (customer.id, customer.commercial_partner_id) AND buyer.id <> d.company_id
 WHERE d.id = ANY($1) AND d.event = 'delivery' AND d.company_id = ANY($2) AND buyer.id = ANY($2)

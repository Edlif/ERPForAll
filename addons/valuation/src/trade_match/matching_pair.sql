-- Each company has valued its own ordinary SO delivery / PO receipt.
-- An address of a company is valid when its commercial partner is that legal entity.
SELECT s.company_id, r.company_id, s.product_id, r.product_id, s.quantity, r.quantity,
       sl.name, rl.name,
       seller.partner_id <> buyer.partner_id
       AND buyer.partner_id IN (customer.id, customer.commercial_partner_id)
       AND seller.partner_id IN (vendor.id, vendor.commercial_partner_id) AS reciprocal
  FROM stock_cost_distribution s
  JOIN stock_posting_book sb ON sb.id = s.book_id AND sb.purpose = 'primary'
  JOIN stock_move sm ON sm.id = s.move_id AND sm.company_id = s.company_id AND sm.state = 'done'
  JOIN sale_stock_delivery_move_link sk
    ON sk.move_id = COALESCE(sm.backorder_root_move_id, sm.id) AND sk.company_id = s.company_id
  JOIN sale_order_line sol ON sol.id = sk.sale_line_id AND sol.company_id = s.company_id
  JOIN sale_order so ON so.id = sol.order_id AND so.company_id = s.company_id
  JOIN res_partner customer ON customer.id = so.partner_id
  JOIN res_company seller ON seller.id = s.company_id
  LEFT JOIN stock_lot sl ON sl.id = s.lot_id
  JOIN stock_cost_distribution r ON r.id = $2 AND r.event = 'receipt'
  JOIN stock_posting_book rb ON rb.id = r.book_id AND rb.purpose = 'primary'
  JOIN stock_move rm ON rm.id = r.move_id AND rm.company_id = r.company_id AND rm.state = 'done'
  JOIN purchase_order_line pol ON pol.id = r.purchase_line_id AND pol.company_id = r.company_id
  JOIN purchase_order po ON po.id = pol.order_id AND po.company_id = r.company_id
  JOIN res_partner vendor ON vendor.id = po.partner_id
  JOIN res_company buyer ON buyer.id = r.company_id
  LEFT JOIN stock_lot rl ON rl.id = r.lot_id
 WHERE s.id = $1 AND s.event = 'delivery'

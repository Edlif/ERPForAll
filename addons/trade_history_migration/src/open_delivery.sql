-- Each input pair must produce precisely one independently attested open detail.
SELECT l.id
FROM unnest($4::bigint[], $5::bigint[], $6::text[]) e(line, movement, reserved)
JOIN sale_order_line l ON l.id=e.line AND l.order_id=$1 AND l.company_id=$3
JOIN sale_order o ON o.id=l.order_id
JOIN stock_picking p ON p.id=$2 AND p.company_id=$3
JOIN stock_warehouse w ON w.id=o.warehouse_id AND w.company_id=$3 AND w.delivery_steps='ship_only'
JOIN stock_picking_type t ON t.id=p.picking_type_id AND t.id=w.out_type_id
    AND t.company_id=$3 AND t.warehouse_id=w.id AND t.code='outgoing'
JOIN stock_location dest ON dest.id=p.location_dest_id AND dest.usage='customer'
JOIN stock_move m ON m.id=e.movement AND m.picking_id=p.id AND m.company_id=$3
-- Registered factors are immutable after catalog use. Compare amounts in their
-- common root exactly; rounding a near miss cannot establish the original demand.
LEFT JOIN uom_reference_use su ON su.uom_id=l.product_uom_id
LEFT JOIN uom_reference_use mu ON mu.uom_id=m.uom_id
JOIN product_product v ON v.id=l.product_id AND v.id=m.product_id
JOIN product_template template ON template.id=v.product_tmpl_id
JOIN stock_move_line d ON d.move_id=m.id AND d.picking_id=p.id AND d.company_id=$3
WHERE p.state='assigned' AND p.origin=o.name AND p.partner_id=o.partner_shipping_id
  AND p.location_id=w.lot_stock_id AND p.date_done IS NULL AND p.owner_id IS NULL
  AND p.backorder_id IS NULL AND p.return_id IS NULL
  AND NOT EXISTS (SELECT 1 FROM stock_picking child WHERE child.backorder_id=p.id OR child.return_id=p.id)
  AND NOT EXISTS (SELECT 1 FROM stock_warehouse_transfer_stage stage WHERE stage.root_id=p.id OR stage.picking_id=p.id)
  AND m.state='assigned' AND m.location_id=p.location_id AND m.location_dest_id=p.location_dest_id
  AND m.date=p.scheduled_date
  AND ((m.uom_id=l.product_uom_id AND m.product_uom_qty=l.product_uom_qty)
       OR (m.uom_id<>l.product_uom_id AND su.root_id=mu.root_id
           AND su.factor>0 AND mu.factor=m.uom_factor AND mu.factor>0
           AND m.product_uom_qty*mu.factor=l.product_uom_qty*su.factor))
  AND m.quantity=e.reserved::numeric AND m.quantity=m.product_uom_qty
  AND m.done_at IS NULL AND NOT m.picked AND m.backorder_root_move_id IS NULL
  AND m.origin_returned_move_id IS NULL AND m.is_scrap IS NOT TRUE AND m.is_inventory IS NOT TRUE
  AND NOT EXISTS (SELECT 1 FROM stock_move_move_rel chain WHERE chain.move_orig_id=m.id OR chain.move_dest_id=m.id)
  AND NOT template.is_storable AND NOT template.is_prepacked_bundle AND template.tracking='none'
  AND l.bundle_snapshot IS NULL AND l.display_type IS NULL AND NOT l.is_downpayment
  AND l.qty_delivered_method='stock_move' AND l.qty_delivered=0 AND l.qty_invoiced=l.product_uom_qty
  AND d.active AND d.membership='open' AND NOT d.child_mode AND NOT d.picked AND d.done_at IS NULL
  AND d.lot_id IS NULL AND d.lot_name IS NULL AND d.owner_id IS NULL
  AND d.package_id IS NULL AND d.result_package_id IS NULL AND d.whole_package_id IS NULL AND d.is_entire_pack IS NOT TRUE
  AND d.product_id=m.product_id AND d.uom_id=m.uom_id AND d.quantity=e.reserved::numeric
  AND d.location_id=m.location_id AND d.location_dest_id=m.location_dest_id

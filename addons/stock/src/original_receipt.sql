-- Independently check every expected move/detail against the locked native records.
SELECT m.id
FROM unnest($3::bigint[], $4::bigint[], $5::bigint[], $6::bigint[], $7::text[])
     e(movement, detail, product, unit, quantity)
JOIN stock_picking p ON p.id=$1 AND p.company_id=$2
JOIN stock_picking_type t ON t.id=p.picking_type_id AND t.company_id=p.company_id AND t.code='incoming'
JOIN stock_location src ON src.id=p.location_id AND src.usage='supplier'
JOIN stock_location dest ON dest.id=p.location_dest_id AND dest.usage='internal'
JOIN stock_move m ON m.id=e.movement AND m.picking_id=p.id AND m.company_id=p.company_id
JOIN stock_move_line d ON d.id=e.detail AND d.move_id=m.id AND d.picking_id=p.id AND d.company_id=p.company_id
JOIN product_product v ON v.id=e.product AND v.id=m.product_id AND v.id=d.product_id
JOIN product_template pt ON pt.id=v.product_tmpl_id
WHERE pt.type='consu' AND NOT pt.is_storable AND NOT pt.is_prepacked_bundle AND pt.tracking='none'
  AND m.uom_id=e.unit AND d.uom_id=e.unit AND m.quantity=e.quantity::numeric
  AND m.product_uom_qty=m.quantity AND d.quantity=m.quantity AND m.quantity>0
  AND d.location_id=m.location_id AND m.location_id=p.location_id
  AND d.location_dest_id=m.location_dest_id AND m.location_dest_id=p.location_dest_id
  AND p.owner_id IS NULL AND p.return_id IS NULL AND p.backorder_id IS NULL AND p.batch_id IS NULL
  AND NOT EXISTS(SELECT FROM stock_picking child WHERE child.return_id=p.id OR child.backorder_id=p.id)
  AND NOT EXISTS(SELECT FROM stock_warehouse_transfer_stage s WHERE s.root_id=p.id OR s.picking_id=p.id)
  AND m.backorder_root_move_id IS NULL AND m.origin_returned_move_id IS NULL AND m.is_scrap IS NOT TRUE AND m.is_inventory IS NOT TRUE
  AND NOT EXISTS(SELECT FROM stock_move_move_rel chain WHERE chain.move_orig_id=m.id OR chain.move_dest_id=m.id)
  AND d.active AND NOT d.child_mode AND d.lot_id IS NULL AND d.lot_name IS NULL AND d.owner_id IS NULL
  AND d.package_id IS NULL AND d.result_package_id IS NULL AND d.whole_package_id IS NULL AND d.is_entire_pack IS NOT TRUE
  AND (($9 AND p.state='done' AND m.state='done' AND d.membership='done' AND m.picked AND d.picked
          AND p.date_done=$8 AND m.date=$8 AND m.done_at=$8 AND d.done_at=$8)
    OR (NOT $9 AND p.state='assigned' AND m.state='assigned' AND d.membership='open' AND NOT m.picked AND NOT d.picked
          AND p.date_done IS NULL AND m.done_at IS NULL AND d.done_at IS NULL))

-- Package components each keep their original move and share one commercial Sales line.
ALTER TABLE sale_stock_delivery_move_link DROP CONSTRAINT IF EXISTS sale_stock_delivery_move_link_line;

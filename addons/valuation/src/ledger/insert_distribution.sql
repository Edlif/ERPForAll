INSERT INTO stock_cost_distribution (
    company_id, book_id, product_id, site_id, cost_site_id,
    move_id, move_line_id, serial_id, lot_id, adjustment_id,
    recognition_date, event, method, quantity, value, source_value,
    currency_id, journal_id, asset_account_id, counterpart_account_id, grni_account_id,
    purchase_line_id, account_move_id, analytic_account_id,
    transaction_currency_id, transaction_amount, exchange_rate, transaction_rounding
) VALUES (
    $1, $2, $3, $4, $5,
    $6, $7, $8, $9, $10,
    $11, $12, $13, $14, $15, $16,
    $17, $18, $19, $20, $21,
    $22, $23, $24,
    $25, $26, $27, $28
) RETURNING id

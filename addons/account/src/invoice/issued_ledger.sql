-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Compare accounting substance before and after the native post. PostgreSQL numeric equality
-- ignores trailing zeros. The canonical representation must do so as well.
SELECT encode(sha256(convert_to(jsonb_agg(jsonb_build_array(
    l.id, l.display_type, l.company_id, l.account_id, l.currency_id, l.partner_id,
    l.is_storno, l.asset_id, l.trading_partner_company_id, l.analytic_account_id,
    l.bill_source_line_id, l.bill_commercial_only, l.bill_dimension_allocation,
    l.product_id, l.product_uom_id, trim_scale(l.quantity), trim_scale(l.price_unit),
    trim_scale(l.discount), l.tax_repartition_line_id, l.analytic_distribution,
    l.date, l.date_maturity, trim_scale(l.balance), trim_scale(l.amount_currency),
    ARRAY(SELECT t.account_tax_id FROM account_move_line_account_tax_rel t
          WHERE t.account_move_line_id=l.id ORDER BY t.account_tax_id)
) ORDER BY l.id)::text, 'UTF8')), 'hex')
FROM account_move_line l WHERE l.move_id=$1

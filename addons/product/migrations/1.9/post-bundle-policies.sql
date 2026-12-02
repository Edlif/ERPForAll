-- Existing product templates predate these ORM defaults. Preserve any configured policies.
UPDATE product_template
SET bundle_pricing = COALESCE(bundle_pricing, 'parent'),
    bundle_returns = COALESCE(bundle_returns, 'whole'),
    is_prepacked_bundle = COALESCE(is_prepacked_bundle, false)
WHERE bundle_pricing IS NULL OR bundle_returns IS NULL OR is_prepacked_bundle IS NULL;

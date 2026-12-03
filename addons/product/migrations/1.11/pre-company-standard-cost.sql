-- SPDX-License-Identifier: MIT OR Apache-2.0
-- The scalar applied to every company that could use the variant. Keep that nominal amount
-- for existing companies. A subsequently created company uses its own property defaults.
DO $migration$
DECLARE
    predecessor regtype;
    max_coefficient CONSTANT numeric := 79228162514264337593543950335;
BEGIN
    LOCK TABLE res_company, product_template IN SHARE MODE;
    LOCK TABLE product_product IN ACCESS EXCLUSIVE MODE;
    SELECT atttypid::regtype INTO STRICT predecessor FROM pg_attribute
    WHERE attrelid = 'product_product'::regclass AND attname = 'standard_price' AND NOT attisdropped;
    IF predecessor = 'jsonb'::regtype THEN
        RETURN;
    END IF;
    IF predecessor <> 'numeric'::regtype THEN
        RAISE EXCEPTION 'Expected a numeric predecessor for product.product.standard_price, found %', predecessor;
    END IF;
    IF EXISTS (SELECT FROM product_product WHERE standard_price IS NOT NULL)
       AND NOT EXISTS (SELECT FROM res_company) THEN
        RAISE EXCEPTION 'Cannot assign previous product costs without a company';
    END IF;
    -- Decimal stores a 96-bit unsigned coefficient and a scale of up to 28.
    -- Validate legacy SQL imports before encoding their amounts for the ORM.
    IF EXISTS (
        SELECT FROM (SELECT DISTINCT trim_scale(standard_price) AS price
                     FROM product_product WHERE standard_price IS NOT NULL) amounts
        WHERE CASE WHEN price NOT BETWEEN -max_coefficient AND max_coefficient THEN true
                   WHEN scale(price) > 28 THEN true
                   ELSE abs(price) * power(10::numeric, scale(price)) > max_coefficient END
    ) THEN
        RAISE EXCEPTION 'A previous standard cost is outside the exact decimal range';
    END IF;

    ALTER TABLE product_product ADD COLUMN migrating_company_cost jsonb;
    -- Shared variants with the same price can use one aggregate, including an explicit zero.
    WITH shared_cost AS MATERIALIZED (
        SELECT cost.value, jsonb_object_agg(c.id::text, trim_scale(cost.value)::text) AS amounts
        FROM (SELECT DISTINCT p.standard_price AS value FROM product_product p
              JOIN product_template t ON t.id=p.product_tmpl_id
              WHERE t.company_id IS NULL AND p.standard_price IS NOT NULL) cost
        CROSS JOIN res_company c
        GROUP BY cost.value
    )
    UPDATE product_product p SET migrating_company_cost =
        CASE WHEN t.company_id IS NULL THEN shared_cost.amounts
             ELSE jsonb_build_object(t.company_id::text, trim_scale(source.standard_price)::text) END
    FROM product_product source
    JOIN product_template t ON t.id=source.product_tmpl_id
    LEFT JOIN shared_cost ON t.company_id IS NULL AND shared_cost.value=source.standard_price
    WHERE p.id=source.id AND source.standard_price IS NOT NULL;

    IF EXISTS (SELECT FROM product_product WHERE standard_price IS NOT NULL AND migrating_company_cost IS NULL) THEN
        RAISE EXCEPTION 'A previous standard cost has no matching product template or company';
    END IF;
    ALTER TABLE product_product ALTER COLUMN standard_price DROP DEFAULT,
                                ALTER COLUMN standard_price DROP NOT NULL,
                                ALTER COLUMN standard_price TYPE jsonb USING migrating_company_cost;
    ALTER TABLE product_product DROP COLUMN migrating_company_cost;
END
$migration$;

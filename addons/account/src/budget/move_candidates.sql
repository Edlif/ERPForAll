-- Use the journal item as the source so that resets still find the old budgets after
-- their analytic facts are removed. Exact intersection amounts are computed from facts.
WITH items AS MATERIALIZED (
    SELECT ml.id,ml.company_id,ml.date,ml.account_id,ml.asset_id,ml.analytic_account_id,ml.analytic_distribution
    FROM account_move_line ml WHERE ml.move_id=ANY($1::bigint[])
), touched AS (
    SELECT i.id item_id, i.analytic_account_id account_id FROM items i WHERE i.analytic_account_id IS NOT NULL
    UNION
    SELECT i.id,v::bigint FROM items i
    CROSS JOIN LATERAL jsonb_object_keys(COALESCE(NULLIF(i.analytic_distribution,'null'::jsonb),'{}'::jsonb)) AS k
    CROSS JOIN LATERAL unnest(string_to_array(k,',')) AS v
), ancestors AS (
    SELECT DISTINCT t.item_id, p.id FROM touched t
    JOIN account_analytic_account cc ON cc.id=t.account_id
    JOIN account_analytic_account p ON p.company_id=cc.company_id AND p.plan_id=cc.plan_id
      AND (cc.id=p.id OR (p.parent_path IS NOT NULL AND starts_with(cc.parent_path,p.parent_path)))
)
SELECT DISTINCT bl.id FROM items i
JOIN account_budget_line bl ON bl.company_id=i.company_id AND i.date BETWEEN bl.date_from AND bl.date_to
JOIN account_budget b ON b.id=bl.budget_id AND b.state='validate'
WHERE (bl.asset_id IS NULL OR bl.asset_id=i.asset_id) AND (bl.account_id IS NULL OR bl.account_id=i.account_id)
  AND (bl.account_group_id IS NULL OR EXISTS (SELECT 1 FROM account_budget_group_member gm
       WHERE gm.group_id=bl.account_group_id AND gm.account_id=i.account_id))
  AND (bl.asset_id IS NOT NULL OR bl.account_id IS NOT NULL OR bl.account_group_id IS NOT NULL OR bl.analytic_account_id IS NOT NULL
      OR EXISTS (SELECT 1 FROM account_budget_line_dimension d WHERE d.budget_line_id=bl.id))
  AND (bl.analytic_account_id IS NULL OR EXISTS (SELECT 1 FROM ancestors a WHERE a.item_id=i.id AND a.id=bl.analytic_account_id))
  AND NOT EXISTS (SELECT 1 FROM account_budget_line_dimension d WHERE d.budget_line_id=bl.id
      AND NOT EXISTS (SELECT 1 FROM ancestors a WHERE a.item_id=i.id AND a.id=d.account_id))
ORDER BY bl.id

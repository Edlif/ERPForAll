-- Start with the requested cost centers. The primary account and additional
-- dimensions can both select one fact, which must contribute only once.
WITH targets AS MATERIALIZED (
    SELECT id, plan_id, parent_path FROM account_analytic_account WHERE id = ANY($4::bigint[])
), eligible AS MATERIALIZED (
    SELECT target.id AS target_id, leaf.id AS account_id
    FROM targets target
    JOIN account_analytic_account leaf ON leaf.company_id=$1 AND leaf.plan_id=target.plan_id
      AND (leaf.id=target.id OR (target.parent_path IS NOT NULL AND starts_with(leaf.parent_path,target.parent_path)))
), memberships AS (
    SELECT direct.id AS line_id, e.target_id
    FROM eligible e
    JOIN account_analytic_line direct ON direct.account_id=e.account_id
    WHERE direct.company_id=$1 AND direct.active AND direct.date BETWEEN $2 AND $3
    UNION ALL
    SELECT d.line_id, e.target_id
    FROM eligible e
    JOIN account_analytic_line_dimension d ON d.account_id=e.account_id
), matched AS (
    SELECT line_id
    FROM memberships
    GROUP BY line_id
    HAVING COUNT(DISTINCT target_id)=(SELECT COUNT(*) FROM targets)
)
SELECT COALESCE(SUM(CASE WHEN $5='revenue' THEN f.amount ELSE -f.amount END),0)
FROM matched JOIN account_analytic_line f ON f.id=matched.line_id
LEFT JOIN account_move_line ml ON ml.id=f.move_line_id AND ml.company_id=f.company_id
LEFT JOIN account_account a ON a.id=COALESCE(ml.account_id,f.general_account_id)
WHERE f.active AND f.company_id=$1 AND f.date BETWEEN $2 AND $3
  AND ($6::bigint[] IS NULL OR COALESCE(ml.account_id,f.general_account_id)=ANY($6))
  AND ($7::bigint IS NULL OR ml.asset_id=$7)
  AND (f.move_line_id IS NULL OR ml.parent_state='posted')
  AND ($6 IS NOT NULL OR $7 IS NOT NULL
    OR ($5='revenue' AND a.internal_group='income')
    OR ($5='capex' AND (a.internal_group IN ('asset','expense') OR ml.asset_id IS NOT NULL))
    OR ($5='opex' AND (a.internal_group='expense' OR (f.move_line_id IS NULL AND f.cost_kind IN ('secondary_distribution','secondary_assessment')))))

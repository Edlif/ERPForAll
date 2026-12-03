-- A single fact carries its signed amount. Its memberships only select the fact.
SELECT COALESCE(SUM(CASE WHEN $5='revenue' THEN f.amount ELSE -f.amount END),0)
FROM account_analytic_line f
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
  AND NOT EXISTS (
    SELECT 1 FROM account_analytic_account target WHERE target.id=ANY($4::bigint[])
    AND NOT EXISTS (
      SELECT 1 FROM (
        SELECT f.account_id AS id
        UNION ALL SELECT d.account_id FROM account_analytic_line_dimension d WHERE d.line_id=f.id
      ) member JOIN account_analytic_account leaf ON leaf.id=member.id
      WHERE leaf.company_id=f.company_id AND leaf.plan_id=target.plan_id
      AND (leaf.id=target.id OR (target.parent_path IS NOT NULL AND starts_with(leaf.parent_path,target.parent_path)))
    )
  )

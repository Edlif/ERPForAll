WITH pattern AS (
  SELECT $1::text::timestamp AS start_at, $2::text::timestamp AS end_at, $3::text AS zone,
    CASE $4::text WHEN 'daily' THEN interval '1 day' WHEN 'weekly' THEN interval '7 days'
      WHEN 'monthly' THEN interval '1 month' WHEN 'yearly' THEN interval '1 year' ELSE interval '0' END AS step
)
SELECT to_char(CASE WHEN n=0 THEN start_at ELSE
    ((((start_at AT TIME ZONE 'UTC') AT TIME ZONE zone) + step*n) AT TIME ZONE zone) AT TIME ZONE 'UTC' END,'YYYY-MM-DD HH24:MI:SS'),
  to_char(CASE WHEN n=0 THEN end_at ELSE
    ((((end_at AT TIME ZONE 'UTC') AT TIME ZONE zone) + step*n) AT TIME ZONE zone) AT TIME ZONE 'UTC' END,'YYYY-MM-DD HH24:MI:SS')
FROM pattern CROSS JOIN generate_series(0,$5::bigint-1) n ORDER BY n

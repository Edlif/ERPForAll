# Monthly transaction tables

The native base addon registers monthly storage in `addons/base/src/monthly.rs`.
Only installed models are provisioned. PostgreSQL 18 stores the rows in range
partitions under `erp_month`. The public table remains the application's read
and write endpoint. The accounting projections in `erp_htap` are independent.

| Public table | Range key |
| --- | --- |
| sale_order, sale_order_line | date_order |
| purchase_order | date_order |
| purchase_order_line | create_date (order deadline is a non-stored related field) |
| hr_attendance | check_in |
| crm_lead | create_date |
| account_move, account_move_line | date |

Existing months, the previous month, this month and the next twelve months
are created during conversion. The owner upkeep task extends the future window.
Missing dates and dates outside the prepared window route to the default leaf.
No retention policy removes historical transactions. Preparing a month already
occupied in the default leaf requires moving its rows in a maintenance window
before attachment. Check the default leaves before importing old history and
prepare the range first with the owner connection.

```sql
SELECT erp_keys.ensure_months('sale_order',DATE '2020-01-01',DATE '2023-12-01');
SELECT c.relname,pg_get_partkeydef(c.oid),count(i.inhrelid) AS leaves
FROM pg_class c JOIN pg_inherits i ON i.inhparent=c.oid
WHERE c.relnamespace='public'::regnamespace AND c.relkind='p'
GROUP BY c.oid,c.relname ORDER BY 1;
```

## Integrity and deployment

The original relation moves to the private erp_keys schema. It retains its
primary key, incoming foreign keys, deletion actions and fields required for
global uniqueness and exclusion checks. Each partitioned parent has a unique
index on id and its time column with NULLS NOT DISTINCT. Triggers maintain the
shared keys in the transaction that changes the row, including moves across
month boundaries. New references target the corresponding erp_keys relation.
Use the ORM to create records. External integrations using ON CONFLICT (id),
direct foreign keys to public tables or TRUNCATE CASCADE must be reviewed
before migration. Do not write to leaves or key tables directly.

Before upgrading base and the affected addons, test a dump with the target
build. Allow for exclusive locks, a second copy of the rows and indexes, WAL,
and sufficient PostgreSQL lock capacity. Stop application writers and back up
the complete database and previous release. Run the normal module upgrade,
identity activation and privilege publication. Verify source and key counts,
constraint enforcement and analytical totals before reopening writes. Keep
both schemas in all backups. The original key relations can retain space from
dropped columns until a table rewrite. Schedule VACUUM FULL of the private key
tables only in a maintenance window if necessary. Restore the matching database
backup and release together for rollback.

Run the SQL regression fixture on an isolated PostgreSQL 18 database.

```sh
psql -X -v ON_ERROR_STOP=1 -f crates/erp-orm/src/partition/monthly_test.sql
```

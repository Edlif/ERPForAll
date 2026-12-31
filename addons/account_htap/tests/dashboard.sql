-- SPDX-License-Identifier: MIT OR Apache-2.0
-- psql -X -v ON_ERROR_STOP=1 -f dashboard.sql in a disposable PostgreSQL 18 database.
-- Compare equivalent balance aggregates, excluding the one-time backfill.
BEGIN;
CREATE TABLE public.account_move_line(
    company_id bigint, account_id bigint, date date, balance numeric, parent_state text);
INSERT INTO public.account_move_line
SELECT 1,1,date '2024-01-01'+(i%730),i%100+0.25,'posted'
FROM generate_series(1,1000000) i;
ANALYZE public.account_move_line;
\ir ../src/schema.sql
SELECT erp_htap.provision_daily('account_move_line');
PREPARE ledger AS
SELECT account_id,company_id,count(*),sum(balance) FROM public.account_move_line
WHERE account_id=1 AND company_id=1 AND parent_state='posted' GROUP BY 1,2;
PREPARE daily AS
SELECT key_id,company_id,sum(qty)::bigint,sum(amount) FROM erp_htap.account_move_line_daily
WHERE key_id=1 AND company_id=1 GROUP BY 1,2;
\timing on
EXECUTE ledger;
EXECUTE daily;
EXECUTE ledger;
EXECUTE daily;
\timing off
DO $$ BEGIN
    ASSERT (SELECT sum(qty)=1000000 AND sum(amount)=49750000 AND count(*)=730
            FROM erp_htap.account_move_line_daily WHERE key_id=1);
END $$;
DEALLOCATE ledger;
DEALLOCATE daily;
ROLLBACK;

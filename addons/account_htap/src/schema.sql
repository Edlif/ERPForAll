-- SPDX-License-Identifier: MIT OR Apache-2.0
-- Only the schema owner provisions storage. Readers get SELECT on the parents only.
CREATE SCHEMA IF NOT EXISTS erp_htap;
REVOKE ALL ON SCHEMA erp_htap FROM PUBLIC;

-- A frozen baseline (shard -1) and live, additive daily buckets. Each statement
-- folds its transition rows before touching the index. Each backend owns its live rows so
-- concurrent postings to the same journal and day never share a summary row.
CREATE OR REPLACE FUNCTION erp_htap.provision_daily(src text) RETURNS void
LANGUAGE plpgsql SET search_path = pg_catalog AS $body$
DECLARE
    dims text;
    dst text;
    op text;
    changes text;
    refs text;
    reader name;
BEGIN
    dims := CASE src
        WHEN 'account_move' THEN
            'company_id, journal_id, date, state, move_type, 0::numeric FROM %s'
        WHEN 'account_move_line' THEN
            'company_id, account_id, date, NULL::text, NULL::text, coalesce(balance,0)
             FROM %s WHERE parent_state=''posted'' AND account_id IS NOT NULL'
        WHEN 'account_bank_statement_line' THEN
            'company_id, journal_id, date, NULL::text, NULL::text, coalesce(amount,0)
             FROM %s WHERE is_reconciled IS NOT TRUE'
    END;
    IF dims IS NULL THEN RAISE EXCEPTION 'Unexpected daily source'; END IF;
    dst := 'erp_htap.' || src || '_daily';
    EXECUTE format('LOCK TABLE public.%I IN SHARE ROW EXCLUSIVE MODE', src);
    IF EXISTS (SELECT FROM pg_class WHERE oid=('public.'||src)::regclass AND relrowsecurity) THEN
        RAISE EXCEPTION 'Daily summaries require a source without row-level security';
    END IF;
    EXECUTE format('CREATE TABLE IF NOT EXISTS %s (
        company_id bigint, key_id bigint, day date, state text, kind text,
        shard integer NOT NULL, qty bigint NOT NULL, amount numeric NOT NULL,
        generation uuid,
        UNIQUE NULLS NOT DISTINCT (key_id,company_id,shard,day,state,kind))',dst);
    FOR reader IN SELECT r.rolname FROM pg_class c
        CROSS JOIN LATERAL aclexplode(c.relacl) a JOIN pg_roles r ON r.oid=a.grantee
        WHERE c.oid=dst::regclass AND a.privilege_type='SELECT' AND a.grantee<>c.relowner
          AND NOT has_table_privilege(r.oid,('public.'||src)::regclass,'SELECT')
    LOOP
        EXECUTE format('REVOKE SELECT ON %s FROM %I',dst,reader);
    END LOOP;
    -- Reprovision also compacts all deltas. DELETE preserves old MVCC snapshots.
    EXECUTE 'DELETE FROM ' || dst;
    EXECUTE format('INSERT INTO %s (shard,qty,amount,generation)
                    VALUES (-2,0,0,gen_random_uuid())',dst);
    EXECUTE format('INSERT INTO %s (company_id,key_id,day,state,kind,shard,qty,amount)
        SELECT c,k,d,s,t,-1,count(*),sum(a) FROM (SELECT %s) b(c,k,d,s,t,a)
        GROUP BY c,k,d,s,t',dst,format(dims,'public.'||src));
    EXECUTE 'ANALYZE ' || dst;

    FOREACH op IN ARRAY ARRAY['insert','update','delete','truncate'] LOOP
        refs := '';
        changes := '';
        IF op IN ('delete','update') THEN
            refs := 'REFERENCING OLD TABLE AS prior_rows ';
            changes := 'SELECT -1, ' || format(dims,'prior_rows');
        END IF;
        IF op IN ('insert','update') THEN
            refs := CASE WHEN op='insert' THEN 'REFERENCING ' ELSE refs END || 'NEW TABLE AS next_rows';
            changes := changes || CASE WHEN op='update' THEN ' UNION ALL ' ELSE '' END ||
                       'SELECT 1, ' || format(dims,'next_rows');
        END IF;
        IF op='truncate' THEN
            changes := format('DELETE FROM %1$s;
                INSERT INTO %1$s (shard,qty,amount,generation) VALUES (-2,0,0,gen_random_uuid());',dst);
        ELSE
            changes := format('INSERT INTO %s AS bucket (company_id,key_id,day,state,kind,shard,qty,amount)
                SELECT c,k,d,s,t,pg_backend_pid(),sum(n),sum(n*a)
                FROM (%s) delta(n,c,k,d,s,t,a)
                GROUP BY c,k,d,s,t HAVING sum(n)<>0 OR sum(n*a)<>0
                ORDER BY k,c,d,s,t
                ON CONFLICT (key_id,company_id,shard,day,state,kind) DO UPDATE
                SET qty=bucket.qty+excluded.qty, amount=bucket.amount+excluded.amount;',dst,changes);
        END IF;
        EXECUTE format($ddl$
            CREATE OR REPLACE FUNCTION erp_htap.daily_%1$s_%2$s() RETURNS trigger
            LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog AS $sync$
            BEGIN
                IF TG_RELID <> 'public.%1$s'::regclass THEN RAISE EXCEPTION 'Invalid daily source'; END IF;
                %3$s
                RETURN NULL;
            END $sync$;
            REVOKE ALL ON FUNCTION erp_htap.daily_%1$s_%2$s() FROM PUBLIC;
            CREATE OR REPLACE TRIGGER erp_daily_%2$s AFTER %2$s ON public.%1$s
                %4$s FOR EACH STATEMENT EXECUTE FUNCTION erp_htap.daily_%1$s_%2$s();
        $ddl$,src,op,changes,refs);
    END LOOP;
END $body$;
REVOKE ALL ON FUNCTION erp_htap.provision_daily(text) FROM PUBLIC;

CREATE OR REPLACE FUNCTION erp_htap.provision(src text) RETURNS void
LANGUAGE plpgsql SET search_path = pg_catalog AS $body$
DECLARE
    dst text;
    pending text;
    part text;
    first_day date;
    next_day date;
    fresh boolean;
    mismatch boolean;
    readers name[];
    reader name;
BEGIN
    IF src NOT IN ('account_move','account_move_line') OR src IS NULL THEN
        RAISE EXCEPTION 'Invalid accounting projection';
    END IF;
    dst := format('erp_htap.%I', src);
    pending := dst || '_pending';
    EXECUTE format('LOCK TABLE public.%I IN SHARE ROW EXCLUSIVE MODE', src);
    IF EXISTS (SELECT FROM pg_class WHERE oid=format('public.%I',src)::regclass AND relrowsecurity) THEN
        RAISE EXCEPTION 'Reporting projections require a source without row-level security';
    END IF;
    fresh := to_regclass(dst) IS NULL;
    IF NOT fresh THEN
        -- Stored extension fields can change on any model upgrade. Rebuild atomically.
        SELECT (SELECT array_agg(ROW(attname,atttypid,atttypmod,attcollation) ORDER BY attnum)
                  FROM pg_attribute WHERE attrelid = ('public.'||src)::regclass
                   AND attnum > 0 AND NOT attisdropped)
            IS DISTINCT FROM
               (SELECT array_agg(ROW(attname,atttypid,atttypmod,attcollation) ORDER BY attnum)
                  FROM pg_attribute WHERE attrelid = dst::regclass
                   AND attnum > 0 AND NOT attisdropped) INTO mismatch;
        -- A previous projection grant is valid only while its source is readable.
        FOR reader IN SELECT r.rolname FROM pg_class c
            CROSS JOIN LATERAL aclexplode(c.relacl) a JOIN pg_roles r ON r.oid=a.grantee
            WHERE c.oid=dst::regclass AND a.privilege_type='SELECT'
              AND a.grantee<>c.relowner
              AND NOT has_table_privilege(r.oid,format('public.%I',src)::regclass,'SELECT')
        LOOP
            EXECUTE format('REVOKE SELECT ON %s FROM %I',dst,reader);
        END LOOP;
        IF mismatch THEN
            SELECT array_agg(r.rolname) INTO readers
              FROM pg_class c CROSS JOIN LATERAL aclexplode(c.relacl) a
              JOIN pg_roles r ON r.oid = a.grantee
             WHERE c.oid = dst::regclass AND a.privilege_type = 'SELECT'
               AND a.grantee <> c.relowner;
            EXECUTE 'DROP TABLE ' || dst;
            fresh := true;
        END IF;
    END IF;
    IF fresh THEN
        EXECUTE format('CREATE TABLE %s (LIKE public.%I) PARTITION BY RANGE (date)',dst,src);
        EXECUTE format('CREATE TABLE %s PARTITION OF %s DEFAULT',pending,dst);
    END IF;

    -- Never take partition DDL locks in the posting path. Drain late/outlying dates
    -- under the source lock during maintenance. NULL related dates stay in DEFAULT.
    FOR first_day IN EXECUTE format(
        'SELECT DISTINCT date_trunc(''month'', date::timestamp)::date FROM %s
          WHERE date IS NOT NULL
         UNION SELECT (date_trunc(''month'',current_date::timestamp)
                       + make_interval(months => n))::date FROM generate_series(-1,12) n
         ORDER BY 1', CASE WHEN fresh THEN 'public.'||src ELSE pending END)
    LOOP
        next_day := (first_day + interval '1 month')::date;
        part := dst || '_' || to_char(first_day,'YYYYMM');
        IF to_regclass(part) IS NULL THEN
            EXECUTE format('CREATE TABLE %s (LIKE %s)',part,dst);
            EXECUTE format('WITH moved AS (DELETE FROM %s WHERE date >= $1 AND date < $2 RETURNING *)
                            INSERT INTO %s SELECT * FROM moved',pending,part)
                USING first_day,next_day;
            EXECUTE format('ALTER TABLE %s ATTACH PARTITION %s FOR VALUES FROM (%L) TO (%L)',
                           dst,part,first_day,next_day);
        END IF;
    END LOOP;
    IF fresh THEN
        EXECUTE format('INSERT INTO %s SELECT * FROM public.%I',dst,src);
        -- id first also serves ORM lookups without a date filter.
        EXECUTE format('CREATE UNIQUE INDEX ON %s (id,date) NULLS NOT DISTINCT',dst);
        IF src = 'account_move' THEN
            CREATE INDEX ON erp_htap.account_move (company_id,state,date,id) INCLUDE (journal_id);
        ELSE
            CREATE INDEX ON erp_htap.account_move_line (move_id,id);
            CREATE INDEX ON erp_htap.account_move_line (company_id,parent_state,date,account_id)
                INCLUDE (journal_id,debit,credit,balance);
            CREATE INDEX ON erp_htap.account_move_line (company_id,account_id,date,id);
            CREATE INDEX ON erp_htap.account_move_line (company_id,partner_id,date,id)
                WHERE partner_id IS NOT NULL;
        END IF;
        FOREACH reader IN ARRAY coalesce(readers, ARRAY[]::name[]) LOOP
            EXECUTE format('GRANT SELECT ON %s TO %I',dst,reader);
        END LOOP;
        EXECUTE 'ANALYZE ' || dst;
    END IF;

    -- The invoice pivot has no date predicate. Cover its grouping and all four
    -- measures, and keep the tax report index proportional to the number of tax lines.
    IF src = 'account_move' THEN
        CREATE INDEX IF NOT EXISTS htap_invoice_groups ON erp_htap.account_move
            (company_id,move_type,partner_id) INCLUDE (amount_untaxed,amount_tax,amount_total,amount_residual)
            WHERE state='posted' AND move_type IN
                ('out_invoice','out_refund','in_invoice','in_refund','out_receipt','in_receipt');
    ELSE
        -- Account-led filters (cash movements, opening balances, aging) can
        -- seek into each month and read amounts without revisiting wide rows.
        CREATE INDEX IF NOT EXISTS htap_posted_accounts ON erp_htap.account_move_line
            (account_id,company_id,date,id)
            INCLUDE (journal_id,move_id,balance,debit,credit,bill_commercial_only)
            WHERE parent_state='posted';
        -- Residuals and overdue counts still need exact installment eligibility.
        CREATE INDEX IF NOT EXISTS htap_open_terms ON erp_htap.account_move_line
            (company_id,move_id,date_maturity)
            INCLUDE (id,journal_id,balance,amount_currency)
            WHERE display_type='payment_term' AND full_reconcile_id IS NULL;
        CREATE INDEX IF NOT EXISTS htap_tax_lines ON erp_htap.account_move_line
            (company_id,date,tax_line_id) INCLUDE (journal_id,debit,credit,balance)
            WHERE parent_state='posted' AND tax_line_id IS NOT NULL;
    END IF;

    -- Generate static statements so PostgreSQL can reuse plans on bulk postings.
    EXECUTE format($ddl$
        CREATE OR REPLACE FUNCTION erp_htap.sync_%1$s() RETURNS trigger
        LANGUAGE plpgsql SECURITY DEFINER SET search_path = pg_catalog AS $sync$
        BEGIN
            IF TG_RELID <> 'public.%1$s'::regclass AND
               pg_partition_root(TG_RELID) IS DISTINCT FROM 'public.%1$s'::regclass THEN
                RAISE EXCEPTION 'Unexpected projection source';
            END IF;
            IF TG_OP = 'TRUNCATE' THEN
                TRUNCATE erp_htap.%1$s;
                RETURN NULL;
            END IF;
            IF TG_OP <> 'INSERT' THEN
                IF OLD.date IS NULL THEN
                    DELETE FROM erp_htap.%1$s WHERE date IS NULL AND id = OLD.id;
                ELSE
                    DELETE FROM erp_htap.%1$s WHERE date = OLD.date AND id = OLD.id;
                END IF;
                IF NOT FOUND THEN
                    RAISE EXCEPTION 'Missing %1$s projection for id %%', OLD.id;
                END IF;
            END IF;
            IF TG_OP <> 'DELETE' THEN
                -- PostgreSQL 18 leaves virtual generated attributes (including debit
                -- and credit) empty in NEW. A primary-key read evaluates them exactly
                -- as the initial backfill does, including storno and extension fields.
                IF NEW.date IS NULL THEN
                    INSERT INTO erp_htap.%1$s SELECT * FROM public.%1$s WHERE id=NEW.id AND date IS NULL;
                ELSE
                    INSERT INTO erp_htap.%1$s SELECT * FROM public.%1$s WHERE id=NEW.id AND date=NEW.date;
                END IF;
                IF NOT FOUND THEN
                    RAISE EXCEPTION 'Missing %1$s source for id %%', NEW.id;
                END IF;
            END IF;
            RETURN NULL;
        END $sync$;
        REVOKE ALL ON FUNCTION erp_htap.sync_%1$s() FROM PUBLIC;
        CREATE OR REPLACE TRIGGER erp_htap_row AFTER INSERT OR UPDATE OR DELETE ON public.%1$s
            FOR EACH ROW EXECUTE FUNCTION erp_htap.sync_%1$s();
        CREATE OR REPLACE TRIGGER erp_htap_truncate AFTER TRUNCATE ON public.%1$s
            FOR EACH STATEMENT EXECUTE FUNCTION erp_htap.sync_%1$s();
    $ddl$,src);
    PERFORM erp_htap.provision_daily(src);
    IF src = 'account_move' THEN
        PERFORM erp_htap.provision_daily('account_bank_statement_line');
    END IF;
END $body$;
REVOKE ALL ON FUNCTION erp_htap.provision(text) FROM PUBLIC;

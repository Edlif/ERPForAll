-- SPDX-License-Identifier: MIT OR Apache-2.0
SELECT
    (SELECT count(*) FROM unnest($2::text[],$3::text[],$4::date[],$5::numeric[])
        WITH ORDINALITY e(ref,entry,day,amount,seq)
     JOIN account_asset_depreciation_line l ON l.asset_id=$1 AND l.history_ref=e.ref
        AND l.depreciation_date=e.day AND l.amount=e.amount AND l.sequence=e.seq
        AND COALESCE(l.manual_posting,false)=(e.ref=ANY($8::text[]))
        AND (e.seq>$6::bigint OR l.state='posted')
     LEFT JOIN ir_model_data x ON x.module=split_part(e.entry,'.',1)
        AND x.name=substr(e.entry,strpos(e.entry,'.')+1) AND x.model='account.move'
     WHERE e.entry='' OR x.res_id=l.move_id)=cardinality($2)
    AND (SELECT count(*) FROM account_asset_depreciation_line WHERE asset_id=$1)=cardinality($2)
    AND (SELECT count(*) FROM unnest($7::text[]) e(ref)
         JOIN ir_model_data x ON x.model='account.move.line' AND x.module=split_part(e.ref,'.',1)
            AND x.name=substr(e.ref,strpos(e.ref,'.')+1)
         JOIN account_asset_acquisition_item p ON p.line_id=x.res_id AND p.asset_id=$1)=cardinality($7)
    AND (SELECT count(*) FROM account_asset_acquisition_item WHERE asset_id=$1)=cardinality($7)

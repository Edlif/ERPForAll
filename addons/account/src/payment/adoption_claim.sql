-- SPDX-License-Identifier: MIT OR Apache-2.0
UPDATE account_payment p SET
    move_id=e.move_id, state='paid', name=e.issued_number, outstanding_account_id=c.clearing_id,
    write_uid=$6, write_date=now() AT TIME ZONE 'UTC',
    history_adoption=jsonb_build_object(
        'payment_ref',e.payment_ref, 'move_ref',e.move_ref, 'original_number',e.issued_number,
        'adjustment_ref',nullif(e.adjustment_ref,''), 'adjustment_id',c.adjustment_id,
        'user_id',$6::bigint, 'adopted_at',now()
    )
FROM unnest($1::bigint[],$2::bigint[],$3::text[],$4::text[],$5::text[],$9::text[])
     e(payment_id,move_id,payment_ref,move_ref,issued_number,adjustment_ref)
JOIN unnest($7::bigint[],$8::bigint[],$10::bigint[]) c(payment_id,clearing_id,adjustment_id)
     ON c.payment_id=e.payment_id
WHERE p.id=e.payment_id

-- Start each access path from its indexed contact or organization. In particular, a contact
-- invited to one old case need not scan every newer ticket in its company to find that case.
WITH tickets AS NOT MATERIALIZED (
    SELECT id, reference, name, state, partner_id, organization_id, portal_named_only
    FROM helpdesk_ticket
    WHERE company_id=$1::bigint
      AND ($3::bigint=0 OR id<$3)
      AND ($4::bigint=0 OR id=$4)
), visible AS (
    (SELECT t.id,t.reference,t.name,t.state,true AS can_reply,true AS can_reopen,true AS can_rate
     FROM tickets t
     WHERE NOT COALESCE(t.portal_named_only,false) AND t.partner_id=$2::bigint
     ORDER BY t.id DESC LIMIT 51)
    UNION ALL
    (SELECT t.id,t.reference,t.name,t.state,false,false,false
     FROM res_partner p
     JOIN helpdesk_portal_grant g ON g.company_id=$1 AND g.contact_id=p.id AND g.organization_id=p.commercial_partner_id
     JOIN tickets t ON t.organization_id=g.organization_id
     WHERE p.id=$2 AND NOT COALESCE(t.portal_named_only,false) AND t.partner_id IS DISTINCT FROM p.id
     ORDER BY t.id DESC LIMIT 51)
    UNION ALL
    (SELECT t.id,t.reference,t.name,t.state,COALESCE(n.can_reply,false),COALESCE(n.can_reopen,false),COALESCE(n.can_rate,false)
     FROM res_partner p
     JOIN helpdesk_portal_ticket_grant n ON n.contact_id=p.id
     JOIN tickets t ON t.id=n.ticket_id AND t.portal_named_only
     WHERE p.id=$2 AND (p.company_id IS NULL OR p.company_id=$1) AND ($4<>0 OR n.listed)
     ORDER BY t.id DESC LIMIT 51)
)
SELECT jsonb_build_object('id',id,'reference',reference,'name',name,'state',state,
                          'can_reply',can_reply,'can_reopen',can_reopen,'can_rate',can_rate)
FROM visible ORDER BY id DESC LIMIT 51

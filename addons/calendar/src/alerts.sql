-- Only the viewer's invitations and reminders. A pending response stays visible
-- even while the viewer browses another week or another ERP app.
WITH mine AS (
    SELECT e.id, e.name, e.start_at, e.end_at, e.reminder_minutes, i.response
      FROM calendar_event e
      LEFT JOIN calendar_invitation i ON i.event_id=e.id AND i.user_id=$2
     WHERE e.company_id=$1 AND NOT e.cancelled AND e.end_at>$3
       AND (e.owner_id=$2 OR i.response IN ('pending','accepted','tentative'))
), due AS (
    SELECT * FROM mine WHERE reminder_minutes>0
       AND start_at <= $3 + reminder_minutes * interval '1 minute'
    ORDER BY start_at,id LIMIT 51
), invitations AS (
    SELECT * FROM mine WHERE response='pending' ORDER BY start_at,id LIMIT 51
)
SELECT kind,jsonb_build_object('id',id,'name',name,'start',to_char(start_at,'YYYY-MM-DD HH24:MI:SS'))
  FROM (
    SELECT 'reminder'::text AS kind,id,name,start_at FROM due
    UNION ALL SELECT 'invitation',id,name,start_at FROM invitations
  ) alerts
 ORDER BY kind,start_at,id

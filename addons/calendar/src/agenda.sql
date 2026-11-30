WITH meetings AS (
    SELECT e.*, owner.name AS organizer, mine.response AS rsvp,
           (e.owner_id=$2 OR mine.id IS NOT NULL) AS participant
    FROM calendar_event e JOIN res_users owner ON owner.id=e.owner_id
    LEFT JOIN calendar_invitation mine ON mine.event_id=e.id AND mine.user_id=$2
    WHERE e.company_id=$1 AND e.cancelled IS NOT TRUE AND e.start_at<$4::text::timestamp
      AND e.end_at>$3::text::timestamp AND ($5::boolean OR e.owner_id=$2 OR mine.id IS NOT NULL)
    ORDER BY e.start_at,e.id LIMIT 1001
)
SELECT jsonb_build_object(
    'id',CASE WHEN participant THEN id ELSE NULL END,
    'name',CASE WHEN participant OR NOT private THEN name ELSE 'Busy' END,
    'owner',organizer,'owner_id',owner_id,'mine',owner_id=$2,'rsvp',rsvp,
    'start',to_char(start_at,'YYYY-MM-DD HH24:MI:SS'),'end',to_char(end_at,'YYYY-MM-DD HH24:MI:SS'),
    'zone',tz,'all_day',all_day
) || CASE WHEN participant THEN jsonb_build_object(
    'external_invitation',external_invitation,'revision',revision,'private',private,'location',location,'description',description,
    'frequency',frequency,'key',series_key,'destination',destination,'reminder',reminder_minutes,
    'guests',guests,'attendees',coalesce((SELECT jsonb_agg(jsonb_build_object('id',u.id,'name',u.name,'response',i.response) ORDER BY u.name)
        FROM calendar_invitation i JOIN res_users u ON u.id=i.user_id WHERE i.event_id=meetings.id),'[]'::jsonb)
) ELSE '{}'::jsonb END
FROM meetings ORDER BY start_at,id

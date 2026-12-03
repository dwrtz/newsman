SELECT d.reader_id AS id,
 min(CASE WHEN opens AND clicks THEN d.delivered_at END) AS first_tracked_at,
 max(CASE WHEN opens AND clicks THEN d.delivered_at END) AS last_delivery_at,
 count(DISTINCT CASE WHEN opens AND clicks AND julianday(d.delivered_at)>=julianday(?1) THEN d.issue_id END) AS delivered_editions,
 max(CASE WHEN e.classification='verified' THEN e.at END) AS last_verified_open_at,
 max(CASE WHEN e.kind='click' AND e.classification='verified' THEN e.at END) AS last_verified_click_at,
 max(CASE WHEN e.kind='open' THEN e.at END) AS last_pixel_at,
 max(CASE WHEN e.kind='open' AND e.classification IN ('machine','proxy') THEN e.at END) AS last_proxy_at,
 max(CASE WHEN e.kind='open' AND e.classification='unknown' THEN e.at END) AS last_ambiguous_at
FROM newsman_tracked_deliveries d
LEFT JOIN newsman_observations e ON e.attempt_id=d.attempt_id
WHERE (?2 IS NULL OR d.reader_id=?2) AND (d.opens OR d.clicks)
GROUP BY d.reader_id

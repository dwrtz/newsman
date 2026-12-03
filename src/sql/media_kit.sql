WITH recipients AS (
  SELECT d.issue_id, d.reader_id, max(d.opens) AS opens, max(d.clicks) AS clicks,
    max(CASE WHEN e.kind='open' THEN 1 ELSE 0 END) AS pixel,
    max(CASE WHEN e.kind='open' AND e.classification='verified' THEN 1 ELSE 0 END) AS direct,
    max(CASE WHEN e.kind='open' AND e.classification IN ('machine','proxy') THEN 1 ELSE 0 END) AS automatic,
    max(CASE WHEN e.kind='open' AND e.classification='unknown' THEN 1 ELSE 0 END) AS ambiguous,
    max(CASE WHEN e.kind='click' AND e.classification='verified' THEN 1 ELSE 0 END) AS clicked
  FROM newsman_tracked_deliveries d
  LEFT JOIN newsman_observations e ON e.attempt_id=d.attempt_id AND julianday(e.at)<julianday(?2)
  WHERE julianday(d.delivered_at)>=julianday(?1) AND julianday(d.delivered_at)<julianday(?2)
    AND (?3 IS NULL OR d.issue_id=?3) AND (d.opens OR d.clicks)
  GROUP BY d.issue_id,d.reader_id
)
SELECT count(DISTINCT issue_id) AS editions, count(*) AS tracked_deliveries,
 count(*) FILTER (WHERE opens) AS open_base, count(*) FILTER (WHERE clicks) AS click_base,
 count(*) FILTER (WHERE opens AND (pixel OR clicked)) AS observed,
 count(*) FILTER (WHERE opens AND (direct OR clicked)) AS verified,
 count(*) FILTER (WHERE opens AND automatic AND NOT (direct OR clicked OR ambiguous)) AS machine_only,
 count(*) FILTER (WHERE clicks AND clicked) AS clickers,
 count(*) FILTER (WHERE opens AND clicks AND (direct OR clicked)) AS ctor_base,
 count(*) FILTER (WHERE opens AND clicks AND clicked) AS ctor_clickers
FROM recipients

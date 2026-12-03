CREATE INDEX IF NOT EXISTS newsman_signal_attempt
ON newsman_records(json_extract(body,'$.attempt_id'),json_extract(body,'$.at'))
WHERE kind IN ('open','click');

CREATE INDEX IF NOT EXISTS newsman_signal_subscriber
ON newsman_records(json_extract(body,'$.subscriber_id'),json_extract(body,'$.classification'),json_extract(body,'$.at'))
WHERE kind IN ('open','click');

CREATE INDEX IF NOT EXISTS newsman_measured_reader
ON newsman_records(json_extract(body,'$.subscriber_id'),json_extract(body,'$.issue_id'))
WHERE kind='attempt' AND json_extract(body,'$.tracking_version')=1;

CREATE INDEX IF NOT EXISTS newsman_measured_date
ON newsman_records(julianday(json_extract(body,'$.delivered_at')))
WHERE kind='attempt' AND json_extract(body,'$.tracking_version')=1;

CREATE VIEW IF NOT EXISTS newsman_tracked_deliveries AS
SELECT id AS attempt_id, json_extract(body,'$.subscriber_id') AS reader_id,
       json_extract(body,'$.issue_id') AS issue_id, json_extract(body,'$.delivered_at') AS delivered_at,
       json_extract(body,'$.open_tracking') AS opens, json_extract(body,'$.click_tracking') AS clicks
FROM newsman_records WHERE kind='attempt' AND json_extract(body,'$.tracking_version')=1
  AND json_extract(body,'$.kind') IN ('campaign','welcome_issue')
  AND json_extract(body,'$.delivered_at') IS NOT NULL;

CREATE VIEW IF NOT EXISTS newsman_observations AS
SELECT kind, json_extract(body,'$.attempt_id') AS attempt_id, json_extract(body,'$.subscriber_id') AS reader_id,
       json_extract(body,'$.classification') AS classification, json_extract(body,'$.at') AS at
FROM newsman_records WHERE kind IN ('open','click') AND json_extract(body,'$.rule_version') IS NOT NULL;

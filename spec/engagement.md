# First-party email engagement

A publication opts into open and click measurement independently. Both settings default to false. The sender freezes the applicable settings for each edition delivery. An older client may omit the new settings in a replacement update. Preserve their current values. A private edition sent on first confirmation uses its send snapshot. Exclude confirmation mail, reminders, previews and labeled proofs from audience statistics.

## Evidence

A tracked HTML edition contains one 1×1 transparent GIF on the publication's public origin. The opaque delivery ID and purpose-bound HMAC identify the attempt. Use a GET to record an observation. Serve a cookieless image with private, no-store, no-cache and must-revalidate directives. HEAD, invalid tokens and erased readers produce no engagement. The plain-text message can carry first-party editorial and sponsor redirects. Unsubscribe and confirmation actions are outside engagement.

Rule version 1 records the event kind, delivery, time, coarse client and network category, delivery-time bucket, classification and reason. The Worker uses request signals only for classification. Mail links use the stored destination for every class. Keep raw addresses and user-agent strings out of engagement records. Subscriber erasure removes linked observations and prevents new ones from old mail.

Known scanner or explicit prefetch requests count as machine activity. A recognized image proxy or an address in Apple's published relay egress ranges produces proxy evidence. A shared Apple network or an unusually fast load can be ambiguous. A recognizable direct mail-client image load or browser image request after the initial ten seconds qualifies as a high-confidence open. An interactive browser navigation with user activation qualifies as a verified click, including through a privacy relay. Ambiguous activity stays observable. Rules estimate human engagement. Blocked images, caching, forwarding and undetected automation limit attribution.

The reference implementation uses a local IPv4/IPv6 range snapshot. Refresh it from Apple's egress CSV with `python3 scripts/update-relay-ranges.py egress-ip-ranges.csv`. Review changes to categories and rule versions together. No lookup service receives reader requests. [Apple relay ranges](https://mask-api.icloud.com/egress-ip-ranges.csv) · [Apple Mail Privacy Protection](https://www.apple.com/legal/privacy/data/en/mail-privacy-protection/)

## Media-kit figures

Count each recipient once per edition. Include SES-confirmed campaign and welcome-edition deliveries within the half-open reporting window. Count evidence received before the end of the window, including observations that preceded delayed delivery feedback. A qualified click implies an open when open tracking was enabled. Labeled proofs, historical unmeasured mail and pre-classification clicks do not contribute to the measured denominator.

| Figure | Numerator | Denominator |
| --- | --- | --- |
| Total open rate | Any pixel load or verified click | Open-tracked deliveries |
| Verified human open rate (estimate) | Direct high-confidence load or verified click | Open-tracked deliveries |
| Machine/proxy-only share | Observed openers with exclusively machine or proxy evidence | All observed openers |
| Unique verified click rate | At least one verified click | Click-tracked deliveries |
| Verified click-to-open rate | At least one verified click | Verified openers with both settings enabled |

Report numerator, denominator, observation dates and tracked edition count. Publish unavailable with a reason for a zero denominator. Show per-edition values through `report_get` with kind `edition`. The dashboard provides trailing 30- and 90-day delivery-weighted rates. Private edition CSV and JSONL exports use the same report. Per-link redirect totals describe raw link requests and unique recipients for those requests.

## Sunset review

Default the configurable inactivity window to 90 days and the minimum to eight distinct editions delivered during that window with both tracking options enabled. Use only active, eligible subscribers. To qualify, the first measured delivery must be at least one full window old and the reader must have no verified engagement during the window. A reader with blocked images and a verified click is engaged. An untracked delivery provides no opportunity for this calculation.

Show the email, recent tracked-edition count, reason, last tracked delivery, last pixel observation and last verified open and click when available. Operators can review all candidates, no observed opens, proxy-only or ambiguous activity, verified readers or insufficient history. The same audience filters power segment previews, saved segments, send preparation and private review CSVs. Applying a sunset requires explicit selection. Recheck status, opportunity and engagement in the suppression transaction, record inactivity as the reason and return the applied and skipped IDs. Keep the historical delivery denominator after suppression.

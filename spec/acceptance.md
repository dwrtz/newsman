# Build and acceptance

Use the MIT-licensed Rust reference implementation for code, local setup and deployment configuration. A conforming installation is a Cloudflare Worker compiled from Rust to WebAssembly with web assets, D1 and private R2. Amazon SES v2 provides email delivery and signed SNS notifications supply feedback. Configure access and credentials in the publisher’s own accounts. An isolated local instance uses a mail capture transport. [Source and setup](https://github.com/dwrtz/newsman)

The pull choices configure the initial display name (`publication_name`), deployment HTTPS origin (`public_origin`), operator time zone (`time_zone`), optional archive handoff delay (`archive_lag_days`), and regional SES identity (`ses_region`). A delay of zero adds no wait. The send time is chosen separately for every actual send. The operator can complete all workflows with the hosted console, recipient pages and MCP.

## Start and secure the workspace (R1, R2)

Build with the pinned Rust dependency lockfile and Wasm target. Use the generated Worker artifact in an isolated Cloudflare-compatible runtime. Provision the initial operator explicitly and close operator access when none is configured. Exercise both the web and bearer-token paths. Try an unauthorized identity, an expired credential, a mismatched resource, an incorrect redirect URI and a revoked grant. Confirm all four scopes permit the full operator tool set while a read-only grant cannot send. Verify that removing a bound operator invalidates their existing grants.

With the email-code profile, test both approved inboxes and an unlisted address. Check single use, browser binding, logout, and the current allowlist for both MCP resources. Exchange one grant per resource and verify that each works only at its intended endpoint. With recipient restrictions enabled, a signup outside the test list creates no recipient or confirmation job. Deliver a proof to an eligible seed, inspect its signed one-click headers and exercise its opt-out.

Connect a hosted client using a permitted HTTPS client metadata document, an exact callback and S256. Exercise the public token exchange, refresh, tool list and a read operation. Verify issuer identification on success, denial and callback errors. A callback that differs from the configured or published URI cannot receive a code. Test negotiation with the March, June and November 2025 Streamable HTTP clients and keep anonymous discovery of protected tools behind OAuth.

Start a fresh browser at the authorization URL. Submit the native email and code forms, approve consent and use the returned code to read the issue list. Test a direct callback and a registered callback that redirects to its connector's canonical host with HTTP 308. The connector receives a GET at each hop, with the original state and issuer and no referrer. The code can be exchanged once using the originally registered URI. Repeat with Deny and verify that the callback receives an access-denied error and no code. A resubmitted consent form offers a fresh connection. Sign out from the console and check that the browser session has ended. Let the browser generate its own request headers throughout.

## Run a one-off send (R2, R3, R4, R5, R6)

1. Start an empty workspace and create a general announcement. Leave the source, archive and feed unset. Use a non-newsletter fixture such as a one-time registration notice and choose the test environment’s configured reply address.
2. Register one synthetic recipient through the hosted form and another through the public reader endpoint. A confirmation-link GET or repeated signup must not add an active recipient. A valid confirmation POST followed by a retry produces one activation. Suppressed and pending recipients stay out of the eligible count.
3. In one interface save a subject, content, plain text and preheader. Open the same revision from the other. Review exact rendered HTML and text. Test a transfer by staging an image or source file through one interface, finishing through the other and comparing the returned hash.
4. Send a proof to a permitted test destination. Prepare a send, inspect its audience, cost and content digest, then commit the exact returned plan. Do the same with a future operator-specified instant. An empty release calendar or external website setting cannot prevent either operation.
5. Repeat the send command in the other interface using the same key. Inspect the campaign and attempt records. A cross-interface retry produces one durable campaign and one submission per eligible recipient. A changed payload with a reused key conflicts.

## Exercise every interface (R2, R4, R7, R8)

Connect a standard remote MCP client to the running Worker and perform discovery. Compare the operator tool names against the full console operation registry and compare the reader surface independently. Check the schemas and spot-check values transferred between interfaces. Every operator command must have a shared authorization and idempotency boundary. Create a test-only web operation with no MCP registration and verify the parity check fails. Retrieve a complete exported file through successive `file_read` calls and compare bytes. [Parity contract](parity.md)

Use one optional source bundle with an explicitly supplied canonical URL and release time. Confirm its archive handoff preserves the supplied identifiers and that a content correction does not enqueue a campaign. An unrelated message with no source metadata can immediately return to normal email sending.

## Delivery and recovery (R3, R6, R7, R9)

| Scenario | Expected outcome |
| --- | --- |
| Concurrent commits, retried queue notification or overlapping schedule ticks | One campaign receipt and one persisted submission fence for each unique eligible recipient. |
| Delivery tick contends with a concurrent feedback or operator write | Retry the local write and continue the batch. Each eligible recipient is submitted once. |
| SES accepts a request but the response is lost | An uncertain attempt remains held until signed provider evidence or deliberate operator resolution. |
| Opt-out after scheduling, before provider submission | The final send boundary excludes that recipient. |
| Opt-out after the provider boundary | The prior submission may finish. Subsequent submissions are blocked. |
| Duplicate or reordered SNS events | The report is stable and an old delivery cannot reverse a complaint or permanent bounce. |
| Signed SNS notification contends with another database write | Retry locally. Persistent contention returns HTTP 503. Redelivering the same message after recovery commits a single receipt and applies the feedback once. |
| Invalid signature or unexpected topic | Delivery and consent state are unchanged. |
| Import replay or rollback | The reviewed eligible set and all new opt-outs survive. See the seven-identity fixture in [migration.md](migration.md). |

Capture actual signup, delivery and report receipts from controlled tests. Inspect one-click headers, validate the endpoint with a controlled seed inbox, and rehearse a restore in isolation ahead of production sending. The operator can see uncertain attempts, inspect the relevant evidence and choose the resulting action in either interface.

## Reference screens

Generate gallery captures from the running console with only synthetic content. Show the overview, the message composer and the page a publisher uses to connect an MCP client. Keep credentials, personal data and live subscriber records out of screenshots. [Overview](shots/overview.png) · [Composer](shots/compose.png) · [HTTP MCP](shots/mcp.png)

Enable the reminder on a controlled installation. Verify the initial signup schedules a reminder 48 hours ahead by default, and after the configured `CONFIRMATION_REMINDER_DELAY_HOURS` when that variable holds a whole number from 1 to 720. At the deadline two maintenance ticks must yield exactly one new confirmation email and a fresh proof. An earlier confirmation or opt-out cancels the reminder. In a connected publication, retry signup, consume the confirmation twice and restart the event consumer before acknowledgement. Check one accepted lead and one linked first confirmation. Verify that an advertising opt-out and a QA-only signup produce no production advertising event.

Exercise first confirmation during an eligible private weekly edition. Confirm that visiting the proof page queues no issue, the first POST queues one, a replay keeps the count at one, and a later overlapping full-list send cannot send the reader a second copy. Verify suppression before dispatch, a paused queue, future and expired windows, and an unrelated targeted send. Inspect both message alternatives and unsubscribe controls. Inspect branded confirmation pages on desktop and mobile and verify that an unconfigured illustration cannot be fetched through the public artwork route.

## Engagement and sunset acceptance

Deliver a measured edition to five controlled readers. Give the first a proxy load, the second a direct image load, the third a proxy load followed by a verified click, the fourth a verified click with images blocked and the fifth a scanner redirect. Repeat fetches and deliver one feedback receipt late. The edition report, dashboard and private CSV show 4/5 total opens, 3/5 verified opens, 1/4 proxy-only share, 2/5 unique verified clicks and 2/3 verified click-to-open. A proof can exercise both URLs without contributing to any numerator or denominator. Exercise HEAD, invalid signatures, unmeasured history and erasure.

Give two active readers 90 days of measured history and eight delivered editions within the window. Review their actual addresses in the private console and CSV. Verify that a new reader has insufficient history. Let one candidate click between review and the operator's apply action. Verify that only the still-eligible reader is suppressed for inactivity, a repeated action is idempotent and both original deliveries still count. [Engagement contract](engagement.md)

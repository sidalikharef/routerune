# Optional RouteRune release mail

This standalone service is **not required by the Rust connector**. Users connect for free without accounts, devices, tracking, billing or email. A website may offer a separate, unchecked opt-in for release notices.

## Design

- One PostgreSQL table: canonical email, consent timestamp, pending/confirmed status, confirmation expiry, SHA-256 hashes of independent cryptographic 256-bit confirmation/removal tokens.
- POST /subscribe accepts JSON {"email":"user@example.org","consent":true}. The same 202 response is returned for eligible, duplicate and existing addresses. A bounded in-memory worker handles database and confirmation delivery independently of the response. The queue is not durable; 202 is acceptance, not delivery proof. Retry after 15 minutes if mail fails. Active confirmed addresses are never resubscribed by another request.
- The emailed GET links only show confirmation/unsubscribe forms; POST changes state (link scanners must not confirm/remove automatically). Confirmation expires in 24 hours, is single use, and is needed before treating an email as subscribed. Removal deletes the row and email; no suppression or tracking table.
- IP-based in-memory request limit (5 per 15 minutes, bounded keys) uses the direct peer address, not untrusted forwarding headers. Behind a shared reverse proxy, configure trusted proxy/network controls separately. PostgreSQL deduplication and resend cooldown protect individual addresses.
- No message campaign endpoint, account system, analytics, or billing. Future release sends must select **confirmed** records only and include the original valid removal mechanism; this implementation does not send release campaigns. Admin/export endpoints intentionally absent.

## Run locally (not deployed)

Requires Go 1.24+, PostgreSQL, an actual authenticated implicit-TLS SMTP relay and configured HTTPS public origin. No real email has been sent or transport delivery verified during development. Without the SMTP settings the service refuses startup; it is not a working public signup until deployed, TLS/reverse proxy and delivery independently tested.

Apply migrations/001_subscribers.sql to a dedicated PostgreSQL database. Set DATABASE_URL, SMTP_HOST, SMTP_PORT (default 465), SMTP_USER, SMTP_PASSWORD, SMTP_FROM, PUBLIC_URL (HTTPS origin such as https://updates.example.org) in your process secret environment. Never commit those values. LISTEN_ADDR defaults to 127.0.0.1:8090; terminate HTTPS at a controlled reverse proxy, disable request/query logging for token links, and use a dedicated reverse-proxy rate limit. Avoid logging subscriber addresses or tokens.

Run go test ./... and go vet ./...; go run . starts the service. The tests use fake in-memory mail/store and never send an email. For privacy maintenance periodically delete expired pending rows using:

    DELETE FROM release_subscribers WHERE status='pending' AND confirmation_expires_at < now();

The service is deliberately minimal; no production or email delivery is claimed.

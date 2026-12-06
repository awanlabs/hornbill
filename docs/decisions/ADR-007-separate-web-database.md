# ADR-007: Web legacy auth in a separate database

- **Status:** Superseded by [ADR-010](ADR-010-local-accounts.md) (2026-12-06): the web database is gone

## Context

The forked web app ships better-auth plus drizzle tables (`users`, `sessions`,
`accounts`, `verifications`, `feedback`). The server's schema also has `users`.

## Decision

The server owns the `hornbill` database. The web app's legacy tables live in
`hornbill_web` (created by `deploy/postgres-init/01-web-database.sql`).

## Consequences

- No table-name collisions, and no shared migration tooling between drizzle and
  sqlx.
- Temporary: once server-side OIDC and API keys land, the web app authenticates
  through the server and the better-auth tables and `hornbill_web` are removed.

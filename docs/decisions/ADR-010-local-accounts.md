# ADR-010: Local accounts with server-side sessions

- **Status:** Accepted (2026-12-06)
- **Supersedes:** [ADR-007](ADR-007-separate-web-database.md)

## Context

Hornbill is going to be reachable from the internet, so it needs real accounts
before that happens. The first plan was OIDC. But most self-hosters, the
primary user included, don't run an identity provider, and Immich shows that
plain local accounts plus optional SSO work well for a family-sized server.

The web app also still carried OpenCut's better-auth setup and its own
`hornbill_web` database (ADR-007). Nothing used it.

## Decision

- **Local accounts in the server.** Email + password, Argon2id (the `argon2`
  crate's defaults), an admin flag, and disable.
- **First-run setup, then admin-created users.** While no account exists,
  `POST /api/auth/setup` creates the admin (an advisory lock makes it safe
  under races). After that there is no public sign-up.
- **Server-side sessions in an opaque cookie.** `hornbill_session` holds 32
  random bytes. Only `sha256(token)` is stored, in `sessions`. The cookie is
  `HttpOnly; SameSite=Lax; Secure` (Secure can be switched off for plain-HTTP
  setups). Sessions slide: 30 days, extended at most once a day. Revocation is
  a row delete, so disabling a user, resetting their password or signing out
  takes effect immediately. No JWTs.
- **API keys** (`hbk_…`, also stored as sha256) in the `x-api-key` header, for
  scripts, the mobile app and MCP clients.
- **CSRF:** SameSite=Lax, plus an `Origin` check against `HORNBILL_PUBLIC_URL`
  on cookie-authenticated writes. API-key requests are exempt.
- **Login abuse:** one message for unknown email and wrong password, a dummy
  hash verify so the timing matches, 10 failures per 15 minutes per email
  (in memory, single API replica), and at most 4 concurrent Argon2 jobs.
- **Web:** better-auth, drizzle, the feedback popover and the `hornbill_web`
  database are removed. The editor talks to `/api/auth/*` through the same
  `/hornbill-api` proxy as everything else.
- `HORNBILL_AUTH_MODE` is `local` (default) or `dev`. `none` is gone.

## Consequences

- One user table, one database, and one place (`server/src/auth/`) that
  decides who a request belongs to. Handlers keep taking `CurrentUser`.
- The browser never sees a token it could leak to scripts (HttpOnly), and the
  API never needs CORS because everything is same-origin through Next.
- The rate limiter and upload registry are in-process. Running more than one
  API replica needs a shared store first.
- No per-IP limit yet: behind Next/Cloudflare every request comes from the
  proxy, so it needs a trusted-proxy setting to read the client address.
- An attacker who knows an email can lock that account out of password login
  for 15 minutes. Acceptable for a homelab; revisit with per-IP limits.
- Deleting a user cascades their rows, but their files stay on disk until a
  storage cleanup job exists.

## Alternatives considered

- **OIDC only.** Needs an identity provider before anyone can sign in. It stays
  on the roadmap as an optional login method mapped onto local users.
- **JWT access tokens.** Stateless, but revocation needs a denylist anyway, and
  a single API replica gains nothing from statelessness.
- **Keep better-auth in Next.js.** Would split users across two databases and
  put auth outside the API that mobile and MCP clients talk to.

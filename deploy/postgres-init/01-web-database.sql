-- The API server owns the `hornbill` database (sqlx migrations).
-- The web app's legacy auth tables (better-auth via drizzle, inherited from
-- OpenCut) live in a separate database until server-side OIDC replaces them;
-- both define a `users` table.
CREATE DATABASE hornbill_web OWNER hornbill;

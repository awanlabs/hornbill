# Never do

Rules for the Rust backend (`server/`, `workers/`, `crates/`). The OpenCut-derived
crates under `rust/` are not yet held to the lint set; new code there should
still follow these.

1. **Never `unwrap`/`expect`/`panic!` outside tests.** Enforced by
   `[workspace.lints]`. Return a `Result`; binaries use `anyhow` with
   `.context(...)`.
2. **Never interpolate values into SQL.** Use `sqlx::query!` bind parameters.
   `format!` into a query string is a review blocker.
3. **Never block the async runtime.** No `std::thread::sleep`, blocking file I/O
   or CPU-heavy loops in async code. Use `tokio::fs`, `tokio::process`, or
   `spawn_blocking`.
4. **Never store absolute paths** in the database. Use `hornbill_storage::RelPath`.
5. **Never hand-write a type the generators own.** `open-api/hornbill-openapi.json`
   and `open-api/typescript-sdk/src/schema.d.ts` are generated. The timeline
   document is defined only in `crates/hornbill-timeline`.
6. **Never return 5xx for bad input or 4xx for server faults.** Clients decide
   whether to fall back to the browser based on that split.
7. **Never leak internal errors to clients.** `ApiError::internal` logs the
   cause and returns a generic message.
8. **Never drop document data.** Unknown fields round-trip through `extra`; do
   not add `deny_unknown_fields` to document types.
9. **Never retry permanent failures.** Bad input is `JobError::Permanent`.
10. **Never add a dependency without checking its license.** `cargo deny check`
    runs in CI; GPL/AGPL crates are not allowed.
11. **Never edit an applied migration.** Add a new one.
12. **Never make workers depend on `server`.** Shared code goes in `crates/`.
13. **Never use `unsafe`.** `unsafe_code = "forbid"` in backend crates.
14. **Never skip the offline cache.** After changing SQL, run
    `cargo sqlx prepare --workspace -- --all-targets` and commit `.sqlx/`.
15. **Never ship `HORNBILL_AUTH_MODE=dev` beyond localhost.**
16. **Never store or log a secret in clear text.** Passwords are Argon2id,
    session tokens and API keys are stored as sha256, and none of them go in
    logs or error messages.
17. **Never reveal whether an account exists.** Login failures share one
    message and one timing (dummy hash verify).

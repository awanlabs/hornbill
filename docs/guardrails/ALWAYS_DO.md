# Always do

1. **Test first where it's cheap.** Pure logic gets unit tests; database code
   gets `#[sqlx::test(migrator = "hornbill_db::MIGRATOR")]`, which runs against
   a fresh database per test. Test the error paths too.
2. **Run the gate before pushing:**
   `cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`.
3. **Regenerate the contract** after changing a route or DTO:
   `open-api/bin/generate.sh`, then commit the JSON and `schema.d.ts`.
4. **Use the newtypes:** `ProjectId`, `UserId`, `RelPath`, `JobKind`, not bare
   `Uuid`/`String`.
5. **Keep handlers thin:** extract → validate → call `hornbill-db` /
   `hornbill-queue` → map errors. Logic that a worker also needs goes in `crates/`.
6. **Pass the executor in.** Repository functions take `impl PgExecutor`; the
   caller decides the transaction. Enqueue in the same transaction as the row it
   refers to.
7. **Scope every query by owner.** Not yours means 404.
8. **Add errors with context:** `thiserror` enums in libraries,
   `anyhow::Context` in binaries.
9. **Document public items** with what they're for, not just what they do.
10. **Write an ADR** (`docs/decisions/`) for decisions that are expensive to
    reverse.
11. **Pin versions** in `[workspace.dependencies]` and `package.json`; upstream
    projects here are pre-1.0.
12. **Prefer borrowing over cloning.** Clone only cheap handles (`PgPool`,
    `Arc`).

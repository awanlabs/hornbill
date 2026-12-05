<!--
Thanks for contributing! Fill in every section; reviewers rely on it.
For anything bigger than a bug fix, please link an issue that was discussed first.
-->

Closes #

## Rationale for changes

<!-- Why is this change needed? What problem does it solve, and for whom?
Link the issue, discussion or ADR if there is one. -->

## What changes does this PR include?

<!-- Summarise the changes so a reviewer knows where to look.
Call out anything risky: migrations, API/schema changes, new dependencies, breaking behaviour. -->

-

## Are these changes tested?

<!-- How did you verify this? Name the tests you added or changed, and any manual checks
(steps, screenshots or recordings for UI changes). If something is not tested, say why. -->

- [ ] Added or updated automated tests
- [ ] Tested manually (steps below)

### Checklist

- [ ] `cargo fmt`, `cargo clippy -- -D warnings` and `cargo test` pass (Rust changes)
- [ ] `bunx tsc --noEmit` passes in `web/` (web changes)
- [ ] Ran `open-api/bin/generate.sh` and committed the result (API route or DTO changes)
- [ ] Ran `cargo sqlx prepare --workspace -- --all-targets` and committed `.sqlx/` (SQL changes)
- [ ] New dependencies have compatible licenses (no GPL/AGPL)
- [ ] Docs or ADR updated if behaviour or architecture changed

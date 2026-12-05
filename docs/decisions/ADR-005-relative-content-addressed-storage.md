# ADR-005: Relative, content-addressed storage paths

- **Status:** Accepted (2026-12-05)

## Decision

The database stores only paths relative to `HORNBILL_STORAGE_ROOT` (`RelPath`,
validated against escaping the root). Originals live at
`library/{owner}/{sha256[0:2]}/{sha256}.{ext}`. Byte access goes through
`trait Storage` (`LocalFs` now, object storage later).

## Consequences

- Moving the root or switching to S3 is configuration, not a migration.
- Identical uploads by the same owner deduplicate automatically.
- Path traversal is rejected at the type level.
- Deleting an original must check that no other asset row references the same
  checksum (same owner).

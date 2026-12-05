# ADR-004: One image, one binary per role; ml in its own image

- **Status:** Accepted (2026-12-05)

## Context

The plan called for a single container image whose role is chosen by
`HORNBILL_ROLE=api|media|render|ml`.

## Decision

- Each Rust role is its own binary: `hornbill-server`, `hornbill-media`,
  `hornbill-render`. One image contains all three; `deploy/entrypoint.sh` runs
  `hornbill-$HORNBILL_ROLE`. Binaries also check `HORNBILL_ROLE` against
  themselves.
- The role is called `server`, not `api`.
- `ml` is a separate Python + CUDA image (as Immich separates machine-learning).

## Consequences

- Workers never depend on the server crate; each binary links only what it
  uses.
- Still one image to build, tag and deploy for the Rust roles.
- The ml image is large (CUDA, CTranslate2); keeping it separate keeps the main
  image small and lets the two release independently.

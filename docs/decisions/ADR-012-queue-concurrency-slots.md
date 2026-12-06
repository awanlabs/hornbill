# ADR-012: Queue concurrency slots for the GPU

- **Status:** Accepted (2026-12-06)

## Context

Server export (render) and transcription (ml) both use the GPU. The only GPU
is a GTX 1060 3 GB, shared through NVIDIA time-slicing, which gives each pod
a "GPU" but no memory isolation. Two GPU jobs at once would share 3 GB and
fail with out-of-memory errors. More GPU nodes may come later, each able to
run its own job. The ML worker is Python and must follow the same rule.

## Decision

Concurrency is part of the Postgres queue:
- Jobs carry an optional **concurrency key** (`gpu`).
- Workers claim with **slots**: `(key, slot)`, e.g. `("gpu", "gpu:haziq-homelab")`.
  Every worker on a machine uses that machine's slot name.
- A keyed job is claimable only by a worker holding a slot for its key, while
  fewer than `concurrency_limits.max_running` (default 1) jobs run in that
  slot. The slot is recorded on the job (`jobs.concurrency_slot`).
- Claims for a slot are serialised with `pg_advisory_xact_lock`, taken in
  sorted order inside the claim transaction.

## Consequences

- Plain SQL, so the Python worker uses it as is (documented in 03 Job queue).
- No separate lock lifecycle: the slot frees whenever the job stops running,
  including when a crashed worker's lease expires.
- A busy GPU doesn't block CPU jobs; jobs without a key are unaffected.
- `/api/health` can say `busy` vs `available` from slot usage.
- Claims for the same slot are serialised. Fine at our job rate.
- Slot names come from configuration (node name). A misnamed slot would allow
  two GPU jobs on one machine; the chart sets it from `spec.nodeName`.

## Alternatives considered

- **Session advisory lock held for the whole job:** ties GPU access to one DB
  connection staying healthy for an hour-long render, and the claim and the
  lock aren't atomic (a worker can claim a job and then wait on the lock).
- **Kubernetes-level exclusivity (one GPU replica, no time-slicing):**
  wastes the GPU for light jobs and doesn't stop render and ML on the same
  replica fighting.
- **A lock service (Redis):** another dependency for one counter.

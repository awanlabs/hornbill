# ADR-011: Helm chart and images on GitHub Container Registry

- **Status:** Accepted (2026-12-06)

## Context

Hornbill needs to run on a k3s homelab managed with ArgoCD and be reachable
from the internet. The roadmap first sketched Kustomize overlays. Images were
only ever built locally.

## Decision

- **A Helm chart in the repo** (`deploy/helm/hornbill`): server, media worker,
  web, an optional bundled Postgres StatefulSet with a nightly `pg_dump`
  CronJob, the library PVC, and an optional Ingress. ArgoCD renders it straight
  from git, so there's no chart repository to publish to.
- **Images on GHCR** (`hornbill-server`, `hornbill-web`), built by GitHub
  Actions on every merge to main and on `v*` tags, using the workflow's own
  `GITHUB_TOKEN`. amd64 only.
- **Versioning:** SemVer, `0.y.z` until stable, pre-releases `-alpha.N`,
  `-beta.N`, `-rc.N`. A tag must match the version in the code. Channel tags
  (`alpha`, `beta`, `rc`) move with each pre-release, and `latest` only with
  stable releases. One workspace version covers server, workers, the API spec
  and both images (see docs/releasing.md).
- **The web image is configured at runtime.** The `/hornbill-api` proxy moved
  from a `next.config` rewrite (frozen at build time) to a route handler
  that reads `HORNBILL_API_URL` per request. Server mode is the web app's
  default (browser-only is an explicit build flag), so the image needs no
  build-time configuration.
- **No generated secrets.** ArgoCD renders with `helm template`, where `lookup`
  and `randAlphaNum` would rotate the Postgres password on every sync. The chart
  takes an existing Secret (or an explicit value) and fails otherwise.
  `DATABASE_URL` is assembled with Kubernetes `$(VAR)` expansion, so the
  password never appears in rendered manifests.

## Consequences

- One chart serves ArgoCD and plain `helm install` alike.
- GHCR packages start private. Setting them public once avoids pull secrets.
- The bundled Postgres is a single instance with dumps, not HA. Users who need
  more can point `externalDatabase` at CloudNativePG or a managed database.
- The web proxy is now our code: it has to keep streaming bodies, `Range`,
  multiple `Set-Cookie` and `Origin` intact (unit tests plus the
  `docker-build-web` check).

## Alternatives considered

- **Kustomize:** fine for one environment, but values-driven options
  (external DB, ingress, RWX vs RWO) would turn into many patches.
- **Docker Hub:** pull rate limits and a separate account and token.
- **Bitnami Postgres subchart:** more knobs than needed, and its images moved
  behind a paywall in 2025.
- **CloudNativePG:** the right tool for HA, but an operator to install and run
  for a single-user homelab.

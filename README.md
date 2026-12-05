<p align="center">
  <img src="web/public/logos/hornbill/logo-512.png" alt="Hornbill" width="120" />
</p>

<h1 align="center">Hornbill</h1>

<p align="center">A friendly, self-hosted video editor. Upload clips, trim, auto-caption, export.</p>

> **Status:** planning / bootstrap. Expect breaking changes.

Hornbill is a CapCut-style editor for casual users (families, students making
presentation videos) that runs on your own server. GPU-accelerated export and
captions run on the server, with an in-browser fallback. The long-term shape is
Immich-like: one server, a web client, and later a mobile app.

## Repository layout

| Path | What | Language |
|------|------|----------|
| `web/` | Editor UI (Next.js), forked from OpenCut | TypeScript |
| `rust/` | Compositor, effects, masks, time crates + WASM bindings (forked from OpenCut) | Rust |
| `server/` | API server (axum + sqlx), source of the OpenAPI spec | Rust |
| `workers/` | Background workers: `media` (probe, proxies), `render` (GPU export), `ml` (captions) | Rust / Python |
| `crates/` | Shared Rust crates: domain, timeline model, db, job queue, storage | Rust |
| `open-api/` | Generated OpenAPI spec and SDKs | JSON / TS |
| `deploy/` | Docker Compose and (later) Kubernetes manifests | |
| `docs/` | Architecture docs and decision records | |

See [`docs/`](docs/README.md) for the architecture, decisions and roadmap.

## Getting started

Prerequisites: [Rust](https://rustup.rs), [wasm-pack](https://rustwasm.github.io/wasm-pack/),
[Bun](https://bun.sh) and Docker.

```bash
docker compose -f deploy/docker-compose.yml up -d db redis serverless-redis-http

# Editor (http://localhost:3000)
cp web/.env.example web/.env.local
bun run build:wasm   # builds rust/wasm -> hornbill-wasm package
bun install
bun dev:web

# API (http://localhost:3283/api/docs) and media worker
export DATABASE_URL=postgres://hornbill:hornbill@localhost:5432/hornbill
HORNBILL_AUTH_MODE=dev cargo run -p hornbill-server
cargo run -p hornbill-media
```

Or run the backend in containers: `docker compose -f deploy/docker-compose.yml up -d server media`.

## Contributing

See [`.github/CONTRIBUTING.md`](.github/CONTRIBUTING.md).

## Credits and license

Hornbill is licensed under the [Apache License 2.0](LICENSE).

Forked from [OpenCut](https://github.com/opencut-app/opencut-classic) (MIT).
The original MIT notice is kept in [`LICENSES/MIT-OpenCut.txt`](LICENSES/MIT-OpenCut.txt);
see [`NOTICE`](NOTICE). Dependencies keep their own licenses.

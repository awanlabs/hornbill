<p align="center">
  <img src="web/public/logos/hornbill/logo-512.png" alt="Hornbill" width="120" />
</p>

<h1 align="center">Hornbill</h1>

<p align="center">High performance self-hosted video editing, made simple.</p>

> [!WARNING]
> Hornbill is **pre-alpha** (`0.1.0-alpha.x`). Expect breaking changes between
> releases, read the release notes before upgrading, and don't rely on it as
> the only copy of your videos. See [releasing](docs/releasing.md) for how
> versions and image tags work.

Hornbill turns a home server into a video studio for everyone in the house.
Upload clips from any device, trim them, add captions automatically, and export
a finished video. The heavy work (captions, rendering) runs on your server's
GPU, so it is fast even on a phone or an old laptop. When the server is busy,
the browser takes over. Your videos stay on hardware you control.

## Features

| Feature                                                                       | Status |
| ----------------------------------------------------------------------------- | ------ |
| Timeline editor in the browser: trim, arrange, text, stickers, effects, masks | ✅     |
| Automatic captions in the browser (Whisper), SRT/ASS import and export        | ✅     |
| Caption style presets                                                         | 🗓️     |
| Export in the browser (WebCodecs)                                             | ✅     |
| Projects saved on the server, with version history                            | 🚧     |
| Resumable uploads for large phone videos                                      | 🗓️     |
| Lightweight edit proxies, so previews stay smooth                             | 🗓️     |
| GPU captions on the server (Whisper; English)                                 | 🗓️     |
| GPU export on the server (NVENC), with automatic browser fallback             | 🗓️     |
| Accounts with single sign-on (OIDC) and API keys                              | 🗓️     |
| Mobile app: upload, one-tap captions, export, share                           | 🗓️     |

✅ available · 🚧 in progress · 🗓️ planned

## Repository layout

| Path        | What                                                                                 | Language      |
| ----------- | ------------------------------------------------------------------------------------ | ------------- |
| `web/`      | Editor UI (Next.js), forked from OpenCut                                             | TypeScript    |
| `rust/`     | Compositor, effects, masks, time crates + WASM bindings (forked from OpenCut)        | Rust          |
| `server/`   | API server (axum + sqlx), source of the OpenAPI spec                                 | Rust          |
| `workers/`  | Background workers: `media` (probe, proxies), `render` (GPU export), `ml` (captions) | Rust / Python |
| `crates/`   | Shared Rust crates: domain, timeline model, db, job queue, storage                   | Rust          |
| `open-api/` | Generated OpenAPI spec and SDKs                                                      | JSON / TS     |
| `deploy/`   | Docker Compose, Helm chart, ArgoCD example                                            |               |
| `docs/`     | Architecture docs and decision records                                               |               |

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
HORNBILL_AUTH_MODE=dev cargo run -p hornbill-server   # no sign-in; drop it to use accounts
cargo run -p hornbill-media
```

The editor keeps projects and media on the server: start the API first, then
`bun dev:web` finds it at `http://localhost:3283` (override with
`HORNBILL_API_URL`). With the default `HORNBILL_AUTH_MODE=local`, the first
visit asks you to create the admin account; the admin adds everyone else under
Settings.

No server? `NEXT_PUBLIC_HORNBILL_BROWSER_ONLY=true bun dev:web` keeps projects
in the browser instead. Projects made that way show up on the projects page
with an offer to import them once you switch to a server (same address only:
browser storage is per site). Before exposing a server, set `HORNBILL_PUBLIC_URL` to the
address people use (it turns on the CSRF origin check).

Or run the backend in containers: `docker compose -f deploy/docker-compose.yml up -d server media`.

To run it on Kubernetes, see [docs/deployment/kubernetes.md](docs/deployment/kubernetes.md)
(Helm chart, images on `ghcr.io`, ArgoCD).

## Contributing

See [`.github/CONTRIBUTING.md`](.github/CONTRIBUTING.md).

## Credits and license

Hornbill is licensed under the [Apache License 2.0](LICENSE).

Forked from [OpenCut](https://github.com/opencut-app/opencut-classic) (MIT).
The original MIT notice is kept in [`LICENSES/MIT-OpenCut.txt`](LICENSES/MIT-OpenCut.txt);
see [`NOTICE`](NOTICE). Dependencies keep their own licenses.

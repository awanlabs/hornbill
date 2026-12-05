# hornbill-wasm

Shared video editor logic compiled to WebAssembly. Consumed by the Hornbill web
editor (`web/`) as the `hornbill-wasm` workspace package.

## Usage

```ts
import { formatTimecode, mediaTimeFromSeconds } from "hornbill-wasm";
```

All exports are documented in the generated TypeScript definitions
(`pkg/hornbill_wasm.d.ts`).

## Source

Functions are implemented in Rust under [`rust/crates/`](../crates/). `pkg/` is
build output (git-ignored); do not edit it.

## Building

`web` depends on `hornbill-wasm` via `workspace:*`, which resolves to
`rust/wasm/pkg`. Build it before `bun install`:

```bash
# From the repo root
bun run build:wasm   # wasm-pack build rust/wasm --target bundler --out-dir pkg
bun install
```

Rebuild on changes while you work:

```bash
bun dev:wasm
```

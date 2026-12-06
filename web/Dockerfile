# syntax=docker/dockerfile:1
#
# Hornbill web app (Next.js standalone). Build from the repository root:
#
#   docker build -f web/Dockerfile -t hornbill-web .
#
# Runtime configuration (no rebuild needed):
#   HORNBILL_API_URL      where /hornbill-api is proxied, e.g. http://hornbill-server:3283
#   NEXT_PUBLIC_SITE_URL  public address, used for metadata
#   FREESOUND_*, UPSTASH_* optional, enable sound search

# --- 1. The compositor, compiled to WebAssembly (the hornbill-wasm package) ---
# WebAssembly is the same on every platform, so this stage runs natively on
# the build machine (no emulation when cross-building).
FROM --platform=$BUILDPLATFORM rust:1.100-bookworm AS wasm
ARG WASM_PACK_VERSION=0.15.1
ARG BUILDARCH
RUN rustup target add wasm32-unknown-unknown \
    && case "${BUILDARCH:-amd64}" in \
         amd64) arch=x86_64 ;; \
         arm64) arch=aarch64 ;; \
         *) echo "unsupported build architecture: ${BUILDARCH}" >&2; exit 1 ;; \
       esac \
    && curl -fsSL "https://github.com/wasm-bindgen/wasm-pack/releases/download/v${WASM_PACK_VERSION}/wasm-pack-v${WASM_PACK_VERSION}-${arch}-unknown-linux-musl.tar.gz" \
       | tar -xz --strip-components=1 -C /usr/local/bin "wasm-pack-v${WASM_PACK_VERSION}-${arch}-unknown-linux-musl/wasm-pack"
WORKDIR /src
# The whole Cargo workspace is needed to resolve the wasm crate.
COPY Cargo.toml Cargo.lock ./
COPY .cargo .cargo
COPY crates crates
COPY server server
COPY workers workers
COPY rust rust
RUN wasm-pack build rust/wasm --release --target bundler --out-dir pkg

# --- 2. Dependencies and the Next.js production build ---
FROM oven/bun:1.4.5 AS builder
WORKDIR /app
COPY package.json bun.lock turbo.json ./
COPY web/package.json web/package.json
COPY open-api/typescript-sdk/package.json open-api/typescript-sdk/package.json
COPY --from=wasm /src/rust/wasm/pkg rust/wasm/pkg
RUN bun install --frozen-lockfile

COPY open-api/typescript-sdk open-api/typescript-sdk
COPY web web

ENV NODE_ENV=production \
    NEXT_TELEMETRY_DISABLED=1
# Published images always use the Hornbill server (projects, media, accounts).
# The server's address is runtime config (HORNBILL_API_URL).
ARG NEXT_PUBLIC_HORNBILL_SERVER_MODE=true
ENV NEXT_PUBLIC_HORNBILL_SERVER_MODE=$NEXT_PUBLIC_HORNBILL_SERVER_MODE
WORKDIR /app/web
RUN bun run build

# --- 3. Runtime ---
FROM oven/bun:1.4.5-slim AS runner
WORKDIR /app
ENV NODE_ENV=production \
    NEXT_TELEMETRY_DISABLED=1 \
    PORT=3000 \
    HOSTNAME=0.0.0.0

RUN groupadd --system --gid 1001 nodejs \
    && useradd --system --uid 1001 --gid nodejs nextjs

# The standalone output keeps the monorepo layout: server.js lives in web/.
COPY --from=builder --chown=nextjs:nodejs /app/web/.next/standalone ./
COPY --from=builder --chown=nextjs:nodejs /app/web/.next/static ./web/.next/static
COPY --from=builder --chown=nextjs:nodejs /app/web/public ./web/public

USER nextjs
EXPOSE 3000
CMD ["bun", "web/server.js"]

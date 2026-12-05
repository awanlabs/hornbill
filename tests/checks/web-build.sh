#!/usr/bin/env bash
set -euo pipefail
source "$(dirname "$0")/../lib.sh"
# check: web production build (next build) with placeholder env
need bun
need_node_modules
# Placeholder values: enough for the build's env validation, never used at runtime.
export NODE_ENV=production
export NEXT_PUBLIC_SITE_URL="${NEXT_PUBLIC_SITE_URL:-http://localhost:3000}"
export DATABASE_URL="postgresql://hornbill:hornbill@localhost:5432/hornbill_web"
export BETTER_AUTH_SECRET="${BETTER_AUTH_SECRET:-build-only-secret}"
export UPSTASH_REDIS_REST_URL="${UPSTASH_REDIS_REST_URL:-http://localhost:8079}"
export UPSTASH_REDIS_REST_TOKEN="${UPSTASH_REDIS_REST_TOKEN:-build-only-token}"
export FREESOUND_CLIENT_ID="${FREESOUND_CLIENT_ID:-placeholder}"
export FREESOUND_API_KEY="${FREESOUND_API_KEY:-placeholder}"
bun run build:web

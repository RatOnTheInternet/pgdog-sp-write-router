#!/usr/bin/env bash
set -euo pipefail

# Resolves exact rustc, pgdog-plugin, PgDog commit, and pg_raw_parse commit
# required to compile a compatible plugin for a given ghcr.io/pgdogdev/pgdog tag.
#
# Usage:
#   ./scripts/resolve-pgdog-versions.sh v0.1.66

PGDOG_VERSION="${1:?Usage: $0 <pgdog-tag> (e.g. v0.1.66)}"
IMAGE="ghcr.io/pgdogdev/pgdog:${PGDOG_VERSION}"

if command -v docker >/dev/null 2>&1; then
    CONTAINER_BIN="docker"
elif command -v podman >/dev/null 2>&1; then
    CONTAINER_BIN="podman"
else
    echo "Error: neither docker nor podman found in PATH" >&2
    exit 1
fi

# Pull image quietly and read the PgDog startup banner
"$CONTAINER_BIN" pull "$IMAGE" >/dev/null

STARTUP_LOG=$(
    "$CONTAINER_BIN" run --rm \
        -e RUST_LOG=info \
        --entrypoint /bin/sh \
        "$IMAGE" \
        -c 'timeout 2 pgdog run 2>&1 || true'
)

BANNER_LINE=$(printf '%s\n' "$STARTUP_LOG" | grep -E 'PgDog .*\[.*pgdog-plugin .*, rustc ' | head -n 1 || true)

if [[ -z "$BANNER_LINE" ]]; then
    echo "Error: could not find PgDog startup version line in container output:" >&2
    printf '%s\n' "$STARTUP_LOG" >&2
    exit 1
fi

# Example banner:
# INFO 🐕 PgDog v0.1.66 [main@4453d6d, pgdog-plugin 0.5.0, rustc 1.96.1 (31fca3adb 2026-06-26)]
PGDOG_REV=$(printf '%s\n' "$BANNER_LINE" | sed -nE 's/.*\[[^@]+@([0-9a-f]+),.*/\1/p')
PGDOG_PLUGIN_VERSION=$(printf '%s\n' "$BANNER_LINE" | sed -nE 's/.*pgdog-plugin ([0-9]+\.[0-9]+\.[0-9]+).*/\1/p')
RUST_VERSION=$(printf '%s\n' "$BANNER_LINE" | sed -nE 's/.*rustc ([0-9]+\.[0-9]+\.[0-9]+).*/\1/p')

if [[ -z "$PGDOG_REV" || -z "$PGDOG_PLUGIN_VERSION" || -z "$RUST_VERSION" ]]; then
    echo "Error: failed to parse versions from banner: $BANNER_LINE" >&2
    exit 1
fi

# Fetch PgDog's workspace Cargo.toml at that exact commit to get the matching pg_raw_parse rev
PGDOG_CARGO_TOML=$(curl -fsSL "https://raw.githubusercontent.com/pgdogdev/pgdog/${PGDOG_REV}/Cargo.toml")
PG_RAW_PARSE_REV=$(
    printf '%s\n' "$PGDOG_CARGO_TOML" \
        | grep -E '^[[:space:]]*pg_raw_parse[[:space:]]*=' \
        | sed -nE 's/.*rev[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' \
        | head -n 1
)

if [[ -z "$PG_RAW_PARSE_REV" ]]; then
    echo "Error: could not extract pg_raw_parse rev from pgdog@${PGDOG_REV} Cargo.toml" >&2
    exit 1
fi

echo "PGDOG_VERSION=${PGDOG_VERSION}"
echo "PGDOG_REV=${PGDOG_REV}"
echo "PGDOG_PLUGIN_VERSION=${PGDOG_PLUGIN_VERSION}"
echo "RUST_VERSION=${RUST_VERSION}"
echo "PG_RAW_PARSE_REV=${PG_RAW_PARSE_REV}"

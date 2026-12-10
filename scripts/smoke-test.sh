#!/usr/bin/env bash
set -euo pipefail

# Verifies that a compiled libpgdog_sp_write_router.so loads cleanly inside
# the official ghcr.io/pgdogdev/pgdog:<version> container with both TOML config
# and environment variable configuration.
#
# Usage:
#   ./scripts/smoke-test.sh <pgdog-version> <path-to-so>
# Example:
#   ./scripts/smoke-test.sh v0.1.66 ./dist/libpgdog_sp_write_router.so

PGDOG_VERSION="${1:?Usage: $0 <pgdog-version> <path-to-so>}"
SO_PATH="${2:?Usage: $0 <pgdog-version> <path-to-so>}"
REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
SO_ABS="$(cd "$(dirname "$SO_PATH")" && pwd)/$(basename "$SO_PATH")"
IMAGE="ghcr.io/pgdogdev/pgdog:${PGDOG_VERSION}"

if [[ ! -f "$SO_ABS" ]]; then
    echo "Error: shared library not found at ${SO_ABS}" >&2
    exit 1
fi

if command -v docker >/dev/null 2>&1; then
    CONTAINER_BIN="docker"
    VOL_OPTS="ro"
elif command -v podman >/dev/null 2>&1; then
    CONTAINER_BIN="podman"
    VOL_OPTS="ro,Z"
else
    echo "Error: neither docker nor podman found in PATH" >&2
    exit 1
fi

echo "==> Checking shared library dependencies (ldd) inside ${IMAGE}"
"$CONTAINER_BIN" run --rm \
    -v "${SO_ABS}:/opt/pgdog/plugins/libpgdog_sp_write_router.so:${VOL_OPTS}" \
    --entrypoint /bin/sh \
    "$IMAGE" \
    -c '
        ldd /opt/pgdog/plugins/libpgdog_sp_write_router.so
        if ldd /opt/pgdog/plugins/libpgdog_sp_write_router.so | grep -q "not found"; then
            echo "Missing shared library dependency!" >&2
            exit 1
        fi
    '

echo "==> Validating examples/pgdog.toml with pgdog configcheck"
"$CONTAINER_BIN" run --rm \
    -e RUST_LOG=info \
    -e LD_LIBRARY_PATH=/opt/pgdog/plugins \
    -v "${SO_ABS}:/opt/pgdog/plugins/libpgdog_sp_write_router.so:${VOL_OPTS}" \
    -v "${REPO_ROOT}/examples/pgdog.toml:/pgdog/pgdog.toml:${VOL_OPTS}" \
    -v "${REPO_ROOT}/examples/users.toml:/pgdog/users.toml:${VOL_OPTS}" \
    -v "${REPO_ROOT}/examples/sp-write-router.toml:/pgdog/sp-write-router.toml:${VOL_OPTS}" \
    --entrypoint /bin/sh \
    "$IMAGE" \
    -c 'pgdog -c /pgdog/pgdog.toml -u /pgdog/users.toml configcheck'

echo "==> Verifying plugin loads cleanly in ${IMAGE} (TOML + ENV merge)"
OUTPUT=$(
    "$CONTAINER_BIN" run --rm \
        -e RUST_LOG=info \
        -e LD_LIBRARY_PATH=/opt/pgdog/plugins \
        -e PGDOG_PRIMARY_FUNCTIONS="audit_log" \
        -v "${SO_ABS}:/opt/pgdog/plugins/libpgdog_sp_write_router.so:${VOL_OPTS}" \
        -v "${REPO_ROOT}/examples/pgdog.toml:/pgdog/pgdog.toml:${VOL_OPTS}" \
        -v "${REPO_ROOT}/examples/users.toml:/pgdog/users.toml:${VOL_OPTS}" \
        -v "${REPO_ROOT}/examples/sp-write-router.toml:/pgdog/sp-write-router.toml:${VOL_OPTS}" \
        --entrypoint /bin/sh \
        "$IMAGE" \
        -c 'timeout 2 pgdog -c /pgdog/pgdog.toml -u /pgdog/users.toml run 2>&1 || true'
)

printf '%s\n' "$OUTPUT"

if ! printf '%s\n' "$OUTPUT" | grep -q 'loaded "pgdog_sp_write_router" plugin'; then
    echo "ERROR: PgDog did not load pgdog_sp_write_router plugin!" >&2
    exit 1
fi

if ! printf '%s\n' "$OUTPUT" | grep -q '3 function(s) active'; then
    echo "ERROR: Expected 3 merged functions (2 from TOML + 1 from ENV)!" >&2
    exit 1
fi

if printf '%s\n' "$OUTPUT" | grep -qiE 'skipping plugin|failed to load'; then
    echo "ERROR: Plugin loading warning/error detected!" >&2
    exit 1
fi

echo "==> Smoke test passed!"

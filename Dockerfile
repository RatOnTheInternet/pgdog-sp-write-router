ARG RUST_VERSION=1.96.1
# Optional overrides used by CI/CD when building against other PgDog releases
ARG PGDOG_REV=""
ARG PG_RAW_PARSE_REV=""

# Stage 1: Compile and unit-test the Rust plugin with the exact rustc version of PgDog
FROM rust:${RUST_VERSION}-slim AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential \
    clang \
    libclang-dev \
    pkg-config \
    git \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

ARG RUST_VERSION
ARG PGDOG_REV
ARG PG_RAW_PARSE_REV

WORKDIR /build

COPY Cargo.toml rust-toolchain.toml ./

# Apply optional version overrides when building for a different PgDog release
RUN set -eu; \
    sed -i -E "s|^channel = \".*\"|channel = \"${RUST_VERSION}\"|" rust-toolchain.toml; \
    if [ -n "${PGDOG_REV}" ]; then \
        sed -i -E "s|(pgdog-plugin = .*rev = \")[^\"]+(\".*)|\1${PGDOG_REV}\2|" Cargo.toml; \
    fi; \
    if [ -n "${PG_RAW_PARSE_REV}" ]; then \
        sed -i -E "s|(pg_raw_parse = .*rev = \")[^\"]+(\".*)|\1${PG_RAW_PARSE_REV}\2|" Cargo.toml; \
    fi

# Pre-build dependencies for fast incremental rebuilds
RUN mkdir src && echo "" > src/lib.rs && cargo build --release && rm -rf src

# Copy real source, run unit tests, and build release .so
COPY src ./src
RUN touch src/lib.rs && cargo test --release && cargo build --release

# Stage 2: Export only the compiled shared library (.so)
# Usage: docker build --output type=local,dest=./dist .
FROM scratch AS artifact
COPY --from=builder /build/target/release/libpgdog_sp_write_router.so /libpgdog_sp_write_router.so

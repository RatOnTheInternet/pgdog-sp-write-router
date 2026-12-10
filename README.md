# pgdog-sp-write-router

[![CI](https://github.com/ratontheinternet/pgdog-sp-write-router/actions/workflows/ci.yml/badge.svg)](https://github.com/ratontheinternet/pgdog-sp-write-router/actions/workflows/ci.yml)
[![PgDog Plugins Docs](https://img.shields.io/badge/PgDog-Plugins%20Docs-blue)](https://docs.pgdog.dev/features/plugins/)
[![PgDog Version](https://img.shields.io/badge/PgDog-v0.1.66-orange)](https://github.com/pgdogdev/pgdog)
[![pgdog-plugin](https://img.shields.io/badge/pgdog--plugin-0.5.0-informational)](https://github.com/pgdogdev/pgdog/tree/main/pgdog-plugin)
[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)

A [PgDog](https://pgdog.dev) plugin written in Rust that forces configured PostgreSQL stored procedures and functions (called via `SELECT`, `CALL`, or `EXPLAIN`) to route to the **primary** database instead of read replicas.

Modeled after PgDog's official [`pgdog-primary-only-tables`](https://github.com/pgdogdev/pgdog/tree/main/plugins/pgdog-primary-only-tables) plugin, it applies the same primary-only routing behavior to write-performing functions and stored procedures.

## Why?

PgDog routes queries by parsing SQL on the proxy side using [`pg_raw_parse`](https://github.com/pgdogdev/pg_raw_parse) without inspecting function bodies in PostgreSQL (`pg_proc`). When an application calls a stored procedure or function with `SELECT my_sp(...)` or `SELECT * FROM my_sp(...)`, PgDog sees a `SELECT` statement and may send it to a **read replica**—causing errors if the function internally executes `INSERT`, `UPDATE`, `DELETE`, or modifies state.

`pgdog-sp-write-router` inspects the parsed PostgreSQL AST on `SELECT`, `CALL`, and `EXPLAIN` statements:

- If any configured function or procedure is invoked, it returns `Route::new(Shard::Unknown, ReadWrite::Write)` so PgDog routes the query to the **primary** while preserving PgDog's sharding behavior.
- For all other queries, it returns `Route::unknown()`, allowing normal `SELECT` traffic to continue using read replicas.

## Requirements & Compatibility

PgDog enforces strict runtime checks when loading plugins via `dlopen(3)`:

1. The plugin must be compiled with the **exact same `rustc` version** as your PgDog binary.
2. The plugin must link against a compatible **`pgdog-plugin` (`major.minor`) version** as your PgDog binary.

Check your PgDog startup log to see the exact versions used by your build:

```text
INFO 🐕 PgDog v0.1.66 [main@4453d6d, pgdog-plugin 0.5.0, rustc 1.96.1 (31fca3adb 2026-06-26)]
```

Default versions pinned in this repository:

| Component | Version |
| --- | --- |
| PgDog | `v0.1.66` (`main@4453d6d`) |
| `pgdog-plugin` | `0.5.0` (git rev `4453d6d`) |
| `pg_raw_parse` | `0.1.0` (git rev `89937b1`) |
| `rustc` | `1.96.1` |

## Building

Requires [`rustup`](https://rustup.rs) (automatically selects `rustc 1.96.1` via [`rust-toolchain.toml`](rust-toolchain.toml)), `gcc`, and `clang`/`libclang` (required by `bindgen`).

If your PgDog instance uses a different commit or Rust version, update `rust-toolchain.toml` and the `rev` pins in `Cargo.toml` to match your PgDog startup log, then build:

```bash
cargo test --release
cargo build --release
```

This produces the shared library at:

```text
target/release/libpgdog_sp_write_router.so
```

## Enabling in PgDog

Place `libpgdog_sp_write_router.so` in a system library path (`/usr/lib`, `/usr/local/lib`, or a directory in `LD_LIBRARY_PATH`), or reference its path directly in `pgdog.toml` (see [PgDog Plugins documentation](https://docs.pgdog.dev/features/plugins/)):

```toml
# 1) Library name (requires libpgdog_sp_write_router.so in /usr/lib or LD_LIBRARY_PATH)
[[plugins]]
name = "pgdog_sp_write_router"
config = "/pgdog/sp-write-router.toml"

# 2) Relative path
# [[plugins]]
# name = "libpgdog_sp_write_router.so"
# config = "/pgdog/sp-write-router.toml"

# 3) Absolute path
# [[plugins]]
# name = "/opt/pgdog/plugins/libpgdog_sp_write_router.so"
# config = "/pgdog/sp-write-router.toml"
```

Make sure `query_parser = "on"` and `read_write_split` are configured in `pgdog.toml`. Note that PgDog does not hot-reload plugins; restart PgDog after updating the `.so` or configuration.

When PgDog starts, verify the plugin loaded cleanly in the logs:

```text
INFO 🐕 PgDog v0.1.66 [main@4453d6d, pgdog-plugin 0.5.0, rustc 1.96.1 (31fca3adb 2026-06-26)]
INFO [pgdog_sp_write_router] loaded config "/pgdog/sp-write-router.toml" (2 function(s) active): ["create_order", "sales.close_register"]
INFO loaded "pgdog_sp_write_router" plugin (v0.1.0) [0.10ms]
```

## Configuration

You can configure the list of primary-only functions and stored procedures via a **TOML config file** (same convention as `pgdog-primary-only-tables`), **environment variables**, or **both** (entries are merged).

### TOML Config File (Recommended)

See [`config.example.toml`](config.example.toml):

```toml
# Matches any schema or unqualified call:
# SELECT create_order(...), SELECT public.create_order(...), CALL create_order(...)
[[functions]]
name = "create_order"

# Matches only calls qualified with the "sales" schema:
# SELECT sales.close_register(...), CALL sales.close_register(...)
[[functions]]
name = "close_register"
schema = "sales"
```

### Environment Variables (Alternative)

You can also pass a comma-separated list via `PGDOG_PRIMARY_FUNCTIONS` (or `PGDOG_WRITE_FUNCTIONS`) without a separate config file:

```bash
PGDOG_PRIMARY_FUNCTIONS="create_order,sales.close_register"
```

```toml
[[plugins]]
name = "pgdog_sp_write_router"
```

### Matching Rules & Supported SQL

All matching is **case-insensitive** and uses O(1) hash lookups per function call:

| Configured rule | Matches | Does not match |
| --- | --- | --- |
| `name = "my_sp"` (no schema) | `SELECT my_sp()`, `SELECT public.my_sp()`, `CALL my_sp()` | `SELECT my_sp_v2()` |
| `name = "close_register"`, `schema = "sales"` | `SELECT sales.close_register()`, `CALL SALES.CLOSE_REGISTER()` | `SELECT close_register()`, `SELECT other.close_register()` |

Supported SQL forms:
- `SELECT my_sp(...)` and `SELECT a, my_sp(b) FROM ...`
- Set-returning functions: `SELECT * FROM public.my_sp(...)`
- CTEs: `WITH x AS (SELECT my_sp(1)) SELECT * FROM x`
- Subqueries & `EXISTS` / `IN`: `SELECT * FROM t WHERE id IN (SELECT my_sp(1))`
- Nested function calls: `SELECT wrapper(my_sp(1))`
- Set operations: `SELECT 1 UNION SELECT my_sp(1)`
- `CALL my_sp(...)` and `CALL sales.close_register(...)`
- `EXPLAIN SELECT my_sp(...)`
- Safe pass-through on string literals (`SELECT 'my_sp(1)'`) and utility/transaction statements (`BEGIN`, `COMMIT`, `SET`, `SHOW`, DDL, DML).

## Prebuilt Binaries & Docker (Optional)

If you run the official `ghcr.io/pgdogdev/pgdog` Docker image and prefer not to install Rust/Clang locally:

- **Prebuilt `.so` binaries:** GitHub [Releases](https://github.com/ratontheinternet/pgdog-sp-write-router/releases) publish `linux/amd64` and `linux/arm64` `.so` builds (with `SHA256SUMS.txt`) verified against official `ghcr.io/pgdogdev/pgdog` releases.
- **Build `.so` in a container:** Export only `libpgdog_sp_write_router.so` using the included [`Dockerfile`](Dockerfile):

  ```bash
  docker build --output type=local,dest=./dist .
  # Output: ./dist/libpgdog_sp_write_router.so
  ```

  To compile for another official PgDog tag without editing files manually:

  ```bash
  eval "$(./scripts/resolve-pgdog-versions.sh v0.1.66)"
  docker build \
    --build-arg RUST_VERSION="$RUST_VERSION" \
    --build-arg PGDOG_REV="$PGDOG_REV" \
    --build-arg PG_RAW_PARSE_REV="$PG_RAW_PARSE_REV" \
    --output type=local,dest=./dist .
  ```

See [`examples/`](examples/) for a sample `pgdog.toml`, `users.toml`, `sp-write-router.toml`, and `docker-compose.yml` mounting the `.so` into the official `ghcr.io/pgdogdev/pgdog` image.

## License

This project is distributed under the MIT license. See [LICENSE](LICENSE) for details.

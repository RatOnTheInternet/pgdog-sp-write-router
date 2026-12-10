//! PgDog plugin that forces configured PostgreSQL stored procedures and functions
//! (`SELECT` / `CALL` / `EXPLAIN`) to route to the primary database instead of read replicas.
//!
//! Configuration can be supplied via:
//! - A TOML config file referenced by `[[plugins]] config = "..."` in `pgdog.toml`
//!   (same convention as PgDog's official `pgdog-primary-only-tables` plugin).
//! - Environment variables `PGDOG_PRIMARY_FUNCTIONS` and/or `PGDOG_WRITE_FUNCTIONS`
//!   (comma-separated list, e.g. `"create_order,sales.close_register"`).
//!
//! If both are provided, their function lists are merged.

mod config;
mod router;

use std::path::PathBuf;
use std::sync::Arc;

use arc_swap::ArcSwap;
use once_cell::sync::Lazy;
use pgdog_plugin::{Config as PluginConfig, Context, PdStr, Plugin, Route};
use tracing::{error, info};

use crate::config::CompiledConfig;

static CONFIG: Lazy<ArcSwap<CompiledConfig>> =
    Lazy::new(|| ArcSwap::from_pointee(CompiledConfig::default()));

pgdog_plugin::plugin!(SpWriteRouter);

pub struct SpWriteRouter;

impl Plugin for SpWriteRouter {
    extern "C-unwind" fn version() -> PdStr<'static> {
        env!("CARGO_PKG_VERSION").into()
    }

    extern "C-unwind" fn init() {
        let env_cfg = CompiledConfig::from_env();
        if !env_cfg.is_empty() {
            info!(
                "[pgdog_sp_write_router] loaded {} function(s) from environment: {:?}",
                env_cfg.len(),
                env_cfg.summary()
            );
        }
        CONFIG.store(Arc::new(env_cfg));
    }

    extern "C-unwind" fn config(config: PluginConfig<'_>) -> bool {
        let plugin_config = config.plugin_config;
        if plugin_config.is_empty() {
            let current = CONFIG.load();
            if current.is_empty() {
                info!(
                    "[pgdog_sp_write_router] initialized with 0 configured functions (no config file or env vars set)"
                );
            }
            return true;
        }

        let path = PathBuf::from(&*plugin_config);
        match CompiledConfig::from_toml_file(&path) {
            Ok(mut merged) => {
                // Preserve any functions also configured via environment variables.
                merged.extend(&CompiledConfig::from_env());
                info!(
                    "[pgdog_sp_write_router] loaded config \"{}\" ({} function(s) active): {:?}",
                    path.display(),
                    merged.len(),
                    merged.summary()
                );
                CONFIG.store(Arc::new(merged));
                true
            }
            Err(err) => {
                error!(
                    "[pgdog_sp_write_router] failed to load config \"{}\": {}",
                    path.display(),
                    err
                );
                false
            }
        }
    }

    fn route(context: Context<'_>) -> Route {
        let cfg = CONFIG.load();
        crate::router::route_query(context, &cfg)
    }
}

#[cfg(test)]
mod tests {
    use pgdog_plugin::{Parameters, PluginVtable, ReadWrite, Shard};

    use super::*;

    #[test]
    fn vtable_exposes_expected_metadata_and_routing() {
        let vtable = PluginVtable::from_plugin::<SpWriteRouter>();
        assert_eq!(&*vtable.pgdog_plugin_api_version(), "0.5.0");
        assert_eq!(&*vtable.plugin_version(), env!("CARGO_PKG_VERSION"));

        let mut cfg = CompiledConfig::default();
        cfg.insert_from_csv("mi_sp, ventas.cerrar_caja");
        CONFIG.store(Arc::new(cfg));

        let write_ast = pg_raw_parse::parse("SELECT mi_sp(1)").unwrap().into_inner();
        let write_ctx = Context {
            shards: 1,
            has_replicas: true,
            has_primary: true,
            in_transaction: false,
            write_override: false,
            query: write_ast.first().unwrap(),
            params: Parameters::default(),
        };
        let write_route = vtable.route(write_ctx);
        assert_eq!(Shard::try_from(write_route.shard), Ok(Shard::Unknown));
        assert_eq!(
            ReadWrite::try_from(write_route.read_write),
            Ok(ReadWrite::Write)
        );

        let read_ast = pg_raw_parse::parse("SELECT * FROM usuarios")
            .unwrap()
            .into_inner();
        let read_ctx = Context {
            shards: 1,
            has_replicas: true,
            has_primary: true,
            in_transaction: false,
            write_override: false,
            query: read_ast.first().unwrap(),
            params: Parameters::default(),
        };
        let read_route = vtable.route(read_ctx);
        assert_eq!(Shard::try_from(read_route.shard), Ok(Shard::Unknown));
        assert_eq!(
            ReadWrite::try_from(read_route.read_write),
            Ok(ReadWrite::Unknown)
        );
    }
}

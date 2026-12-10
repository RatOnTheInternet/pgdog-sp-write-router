use std::ops::ControlFlow;

use pg_raw_parse::walk::{self, Recurse};
use pg_raw_parse::{Node, nodes};
use pgdog_plugin::prelude::*;

use crate::config::CompiledConfig;

/// Evaluates a parsed statement against the configured write functions/procedures.
///
/// Returns `Route::new(Shard::Unknown, ReadWrite::Write)` when any configured
/// function or stored procedure is invoked, forcing PgDog to route the query
/// to the primary while leaving sharding decisions to PgDog.
///
/// Returns `Route::unknown()` for all other queries so normal `SELECT` traffic
/// continues to use read replicas.
pub(crate) fn route_query(context: Context<'_>, config: &CompiledConfig) -> Route {
    if config.is_empty() {
        return Route::unknown();
    }

    if statement_calls_any_function(context.query.stmt(), config) {
        return Route::new(Shard::Unknown, ReadWrite::Write);
    }

    Route::unknown()
}

pub(crate) fn statement_calls_any_function(stmt: Node<'_>, config: &CompiledConfig) -> bool {
    // PostgreSQL's raw_expression_tree_walker (used by walk_manual) only supports
    // expression/DML nodes and panics on utility statements (SET, BEGIN, EXPLAIN, CALL, etc.).
    // Inspect only the statement types that can be misrouted as reads or invoke procedures.
    match stmt {
        Node::SelectStmt(select) => select_calls_any_function(select, config),
        Node::CallStmt(call_stmt) => call_stmt
            .funccall()
            .is_some_and(|func_call| matches_func_call(func_call, config)),
        Node::ExplainStmt(explain) => statement_calls_any_function(explain.query(), config),
        _ => false,
    }
}

fn select_calls_any_function(select: &nodes::SelectStmt, config: &CompiledConfig) -> bool {
    let matched = walk::walk_manual(select.into(), |node| match node {
        Node::FuncCall(func_call) => {
            if matches_func_call(func_call, config) {
                ControlFlow::Break(true)
            } else {
                Recurse::yes()
            }
        }
        _ => Recurse::yes(),
    });

    matched.unwrap_or(false)
}

fn matches_func_call(func_call: &nodes::FuncCall, config: &CompiledConfig) -> bool {
    let parts: Vec<String> = func_call
        .funcname()
        .iter()
        .filter_map(|node| match node {
            Node::String(s) => s.sval().map(|v| v.to_lowercase()),
            _ => None,
        })
        .collect();

    if parts.is_empty() {
        return false;
    }

    config.matches(&parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> CompiledConfig {
        CompiledConfig::from_toml_str(
            r#"
            [[functions]]
            name = "mi_sp"

            [[functions]]
            name = "cerrar_caja"
            schema = "ventas"
            "#,
        )
        .unwrap()
    }

    #[test]
    fn detects_configured_function_and_procedure_calls() {
        let cfg = test_config();

        let queries_write = [
            "SELECT mi_sp(1, 'abc')",
            "SELECT MI_SP(1, 'abc')",
            "SELECT * FROM public.mi_sp(10)",
            "SELECT a, mi_sp(b) FROM otra_tabla",
            "WITH x AS (SELECT mi_sp(1)) SELECT * FROM x",
            "SELECT * FROM t WHERE id IN (SELECT mi_sp(1))",
            "SELECT * FROM t WHERE EXISTS (SELECT 1 FROM ventas.cerrar_caja(42))",
            "SELECT mi_sp(otro_sp(1))",
            "SELECT otro_sp(mi_sp(1))",
            "EXPLAIN SELECT mi_sp(1)",
            "SELECT 1 UNION SELECT mi_sp(1)",
            "CALL mi_sp(1)",
            "CALL public.mi_sp(1)",
            "SELECT ventas.cerrar_caja(42)",
            "SELECT VENTAS.CERRAR_CAJA(42)",
            "CALL ventas.cerrar_caja(42)",
        ];

        for sql in queries_write {
            let parsed = pg_raw_parse::parse(sql).unwrap();
            let stmt = parsed.stmts().next().unwrap();
            assert!(
                statement_calls_any_function(stmt, &cfg),
                "Expected write route for: {sql}"
            );
        }

        let queries_passthrough = [
            "SELECT * FROM usuarios WHERE id = 1",
            "SELECT count(*) FROM pedidos",
            "SELECT otro_esquema.cerrar_caja(42)",
            "SELECT cerrar_caja(42)",
            "SELECT mi_sp_otro(1)",
            "SELECT 'mi_sp(1)' AS literal_text",
            "EXPLAIN SELECT * FROM usuarios WHERE id = 1",
            "CALL otro_sp(1)",
            "BEGIN",
            "COMMIT",
            "SET application_name = 'api'",
            "SHOW server_version",
            "INSERT INTO usuarios (id) VALUES (1)",
            "CREATE TABLE tmp_test (id int)",
        ];

        for sql in queries_passthrough {
            let parsed = pg_raw_parse::parse(sql).unwrap();
            let stmt = parsed.stmts().next().unwrap();
            assert!(
                !statement_calls_any_function(stmt, &cfg),
                "Did not expect write route for: {sql}"
            );
        }
    }

    #[test]
    fn route_query_returns_write_or_unknown() {
        let cfg = test_config();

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
        let route = route_query(write_ctx, &cfg);
        assert_eq!(Shard::try_from(route.shard), Ok(Shard::Unknown));
        assert_eq!(ReadWrite::try_from(route.read_write), Ok(ReadWrite::Write));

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
        let route = route_query(read_ctx, &cfg);
        assert_eq!(Shard::try_from(route.shard), Ok(Shard::Unknown));
        assert_eq!(ReadWrite::try_from(route.read_write), Ok(ReadWrite::Unknown));
    }
}

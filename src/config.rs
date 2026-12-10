use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Supported environment variables for defining write functions/procedures
/// as a comma-separated list (e.g. `"my_sp,sales.close_register"`).
pub const ENV_PRIMARY_FUNCTIONS: &str = "PGDOG_PRIMARY_FUNCTIONS";
pub const ENV_WRITE_FUNCTIONS: &str = "PGDOG_WRITE_FUNCTIONS";

/// A single function or stored procedure rule in the plugin's TOML config file.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct FunctionRule {
    pub name: String,
    pub schema: Option<String>,
}

/// Raw TOML configuration schema (mirrors official `pgdog-primary-only-tables`).
#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub struct FileConfig {
    #[serde(default)]
    pub functions: Vec<FunctionRule>,
}

/// Pre-indexed, case-insensitive lookup tables for O(1) routing checks.
#[derive(Default, Debug, Clone)]
pub struct CompiledConfig {
    unqualified: HashSet<String>,
    qualified: HashSet<(String, String)>,
}

impl CompiledConfig {
    pub fn is_empty(&self) -> bool {
        self.unqualified.is_empty() && self.qualified.is_empty()
    }

    pub fn len(&self) -> usize {
        self.unqualified.len() + self.qualified.len()
    }

    pub fn insert_rule(&mut self, rule: &FunctionRule) {
        let name = rule.name.trim().to_lowercase();
        if name.is_empty() {
            return;
        }

        match rule.schema.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(schema) => {
                self.qualified.insert((schema.to_lowercase(), name));
            }
            None => {
                self.unqualified.insert(name);
            }
        }
    }

    pub fn insert_from_csv(&mut self, raw: &str) {
        for entry in raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((schema, name)) = entry.rsplit_once('.') {
                self.insert_rule(&FunctionRule {
                    name: name.to_string(),
                    schema: Some(schema.to_string()),
                });
            } else {
                self.insert_rule(&FunctionRule {
                    name: entry.to_string(),
                    schema: None,
                });
            }
        }
    }

    pub fn extend(&mut self, other: &CompiledConfig) {
        self.unqualified.extend(other.unqualified.iter().cloned());
        self.qualified.extend(other.qualified.iter().cloned());
    }

    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        for var_name in [ENV_PRIMARY_FUNCTIONS, ENV_WRITE_FUNCTIONS] {
            if let Ok(raw) = std::env::var(var_name) {
                cfg.insert_from_csv(&raw);
            }
        }
        cfg
    }

    pub fn from_toml_str(contents: &str) -> Result<Self, toml::de::Error> {
        let parsed: FileConfig = toml::from_str(contents)?;
        let mut cfg = Self::default();
        for rule in &parsed.functions {
            cfg.insert_rule(rule);
        }
        Ok(cfg)
    }

    pub fn from_toml_file(path: &Path) -> Result<Self, Box<dyn std::error::Error>> {
        let mut file = File::open(path)?;
        let mut contents = String::new();
        file.read_to_string(&mut contents)?;
        Ok(Self::from_toml_str(&contents)?)
    }

    /// Checks whether a parsed SQL `funcname` (already lowercased identifier parts)
    /// matches any configured rule.
    pub fn matches(&self, parts: &[String]) -> bool {
        let Some(func_name) = parts.last() else {
            return false;
        };

        if self.unqualified.contains(func_name) {
            return true;
        }

        if parts.len() >= 2 {
            let schema = &parts[parts.len() - 2];
            if self.qualified.contains(&(schema.clone(), func_name.clone())) {
                return true;
            }
        }

        false
    }

    /// Human-readable sorted list of configured entries for startup logging.
    pub fn summary(&self) -> Vec<String> {
        let mut items: Vec<String> = self
            .unqualified
            .iter()
            .cloned()
            .chain(
                self.qualified
                    .iter()
                    .map(|(schema, name)| format!("{schema}.{name}")),
            )
            .collect();
        items.sort();
        items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_csv_with_whitespace_and_mixed_case() {
        let mut cfg = CompiledConfig::default();
        cfg.insert_from_csv("  My_SP , sales.Close_Register , , PUBLIC.Audit_Log ");

        assert_eq!(cfg.len(), 3);
        assert!(cfg.matches(&["my_sp".into()]));
        assert!(cfg.matches(&["public".into(), "my_sp".into()]));
        assert!(cfg.matches(&["sales".into(), "close_register".into()]));
        assert!(!cfg.matches(&["other".into(), "close_register".into()]));
        assert!(!cfg.matches(&["close_register".into()]));
        assert!(cfg.matches(&["public".into(), "audit_log".into()]));
    }

    #[test]
    fn parses_toml_config_file() {
        let toml = r#"
            [[functions]]
            name = "create_order"

            [[functions]]
            name = "Close_Register"
            schema = "Sales"
        "#;

        let cfg = CompiledConfig::from_toml_str(toml).unwrap();
        assert_eq!(cfg.len(), 2);
        assert!(cfg.matches(&["create_order".into()]));
        assert!(cfg.matches(&["public".into(), "create_order".into()]));
        assert!(cfg.matches(&["sales".into(), "close_register".into()]));
        assert!(!cfg.matches(&["public".into(), "close_register".into()]));
    }
}

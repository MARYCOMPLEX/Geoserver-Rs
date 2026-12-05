//! Strict SQL View parameter (`viewparams`) regex + default validator (`SEC-10`, `R16`).
//!
//! Security invariants:
//! - Every SQL view parameter MUST declare an explicit validation regex AND a valid default value.
//! - Validation regexes are strictly full-string anchored (`\A(?:...)\z`) so an attacker cannot
//!   smuggle SQL injection after a valid prefix or newline.
//! - Unknown parameters are rejected; validated output is returned strictly for SQL bind parameters
//!   (never raw SQL string interpolation).

use gs_kernel::{GsError, GsResult};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Default maximum byte length of an individual SQL view parameter value.
pub const DEFAULT_MAX_VIEWPARAM_LEN: usize = 256;

/// Declarative specification for one parameterized SQL View parameter (`CAT-30`, `SEC-10`, `R16`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SqlViewParamSpec {
    pub name: String,
    pub default_value: String,
    pub validation_regex: String,
    #[serde(default = "default_max_len")]
    pub max_len: usize,
}

const fn default_max_len() -> usize {
    DEFAULT_MAX_VIEWPARAM_LEN
}

impl SqlViewParamSpec {
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        default_value: impl Into<String>,
        validation_regex: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            default_value: default_value.into(),
            validation_regex: validation_regex.into(),
            max_len: DEFAULT_MAX_VIEWPARAM_LEN,
        }
    }
}

#[derive(Debug, Clone)]
struct CompiledParam {
    spec: SqlViewParamSpec,
    anchored_regex: Regex,
}

/// Validated, bind-ready SQL view parameter map (`R16`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ValidatedSqlViewParams {
    values: BTreeMap<String, String>,
}

impl ValidatedSqlViewParams {
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.values.get(name).map(String::as_str)
    }

    #[must_use]
    pub fn as_map(&self) -> &BTreeMap<String, String> {
        &self.values
    }

    #[must_use]
    pub fn into_map(self) -> BTreeMap<String, String> {
        self.values
    }
}

/// Compiled SQL View parameter validator enforcing anchored regexes and verified defaults (`R16`).
#[derive(Debug, Clone)]
pub struct SqlViewParamValidator {
    params: BTreeMap<String, CompiledParam>,
}

impl SqlViewParamValidator {
    /// Compile and self-validate all SQL View parameter specifications.
    ///
    /// Fails closed if any parameter name is invalid, any regex fails to compile,
    /// or any parameter's `default_value` does not itself match its anchored validation regex.
    pub fn compile(specs: Vec<SqlViewParamSpec>) -> GsResult<Self> {
        let mut params = BTreeMap::new();
        for spec in specs {
            validate_param_name(&spec.name)?;
            if spec.validation_regex.trim().is_empty() {
                return Err(GsError::Config {
                    message: format!(
                        "SQL view parameter '{}' MUST declare a non-empty validation_regex (R16)",
                        spec.name
                    ),
                });
            }
            // Anchor with \A(?:...)\z so neither trailing payloads nor embedded newlines bypass validation.
            let anchored_src = format!(r"\A(?:{})\z", spec.validation_regex);
            let anchored_regex = Regex::new(&anchored_src).map_err(|e| GsError::Config {
                message: format!(
                    "invalid validation_regex for SQL view parameter '{}': {e}",
                    spec.name
                ),
            })?;

            if spec.default_value.contains('\0')
                || spec.default_value.len() > spec.max_len.max(1)
                || !anchored_regex.is_match(&spec.default_value)
            {
                return Err(GsError::Config {
                    message: format!(
                        "default_value for SQL view parameter '{}' does not satisfy its own validation_regex",
                        spec.name
                    ),
                });
            }

            if params
                .insert(
                    spec.name.clone(),
                    CompiledParam {
                        spec,
                        anchored_regex,
                    },
                )
                .is_some()
            {
                return Err(GsError::Config {
                    message: "duplicate SQL view parameter name declared".to_owned(),
                });
            }
        }
        Ok(Self { params })
    }

    /// Validate a map of caller-supplied `viewparams`, filling omitted parameters with their verified defaults.
    pub fn validate_map(
        &self,
        supplied: &BTreeMap<String, String>,
    ) -> GsResult<ValidatedSqlViewParams> {
        for key in supplied.keys() {
            if !self.params.contains_key(key) {
                return Err(GsError::InvalidParameter {
                    locator: "viewparams".to_owned(),
                    message: format!("undeclared SQL view parameter '{key}' is rejected"),
                });
            }
        }

        let mut resolved = BTreeMap::new();
        for (name, compiled) in &self.params {
            let value = match supplied.get(name) {
                Some(raw) => {
                    if raw.contains('\0') {
                        return Err(GsError::Security {
                            message: format!(
                                "SQL view parameter '{name}' contains forbidden NUL byte"
                            ),
                        });
                    }
                    if raw.len() > compiled.spec.max_len.max(1) {
                        return Err(GsError::InvalidParameter {
                            locator: "viewparams".to_owned(),
                            message: format!(
                                "SQL view parameter '{name}' exceeds max length {}",
                                compiled.spec.max_len
                            ),
                        });
                    }
                    if !compiled.anchored_regex.is_match(raw) {
                        return Err(GsError::Security {
                            message: format!(
                                "SQL view parameter '{name}' failed validation regex"
                            ),
                        });
                    }
                    raw.clone()
                }
                None => compiled.spec.default_value.clone(),
            };
            resolved.insert(name.clone(), value);
        }

        Ok(ValidatedSqlViewParams { values: resolved })
    }

    /// Parse an OGC `viewparams=k1:v1;k2:v2` KVP string (supporting `\;`, `\:`, `\\` escapes)
    /// and validate all parameters against the compiled specs (`R16`).
    pub fn parse_and_validate_kvp(&self, raw: &str) -> GsResult<ValidatedSqlViewParams> {
        let mut supplied = BTreeMap::new();
        if raw.trim().is_empty() {
            return self.validate_map(&supplied);
        }

        let pairs = split_escaped(raw, ';');
        for pair in pairs {
            if pair.trim().is_empty() {
                continue;
            }
            let (raw_key, raw_val) = split_first_unescaped(&pair, ':').ok_or_else(|| {
                GsError::InvalidParameter {
                    locator: "viewparams".to_owned(),
                    message: "malformed viewparams entry (expected key:value)".to_owned(),
                }
            })?;
            let key = unescape_viewparam(raw_key.trim());
            let val = unescape_viewparam(&raw_val);
            if supplied.insert(key.clone(), val).is_some() {
                return Err(GsError::InvalidParameter {
                    locator: "viewparams".to_owned(),
                    message: format!("duplicate SQL view parameter '{key}'"),
                });
            }
        }
        self.validate_map(&supplied)
    }
}

fn validate_param_name(name: &str) -> GsResult<()> {
    if name.is_empty() || name.len() > 64 {
        return Err(GsError::Config {
            message: "SQL view parameter name must be 1..=64 ASCII characters".to_owned(),
        });
    }
    let mut chars = name.chars();
    let first = chars.next().expect("non-empty checked above");
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(GsError::Config {
            message: format!("invalid SQL view parameter identifier '{name}'"),
        });
    }
    Ok(())
}

fn split_escaped(input: &str, delim: char) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            cur.push('\\');
            cur.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == delim {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    if escaped {
        cur.push('\\');
    }
    parts.push(cur);
    parts
}

fn split_first_unescaped(input: &str, delim: char) -> Option<(String, String)> {
    let mut escaped = false;
    for (idx, ch) in input.char_indices() {
        if escaped {
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == delim {
            return Some((input[..idx].to_owned(), input[idx + ch.len_utf8()..].to_owned()));
        }
    }
    None
}

fn unescape_viewparam(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            } else {
                out.push('\\');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

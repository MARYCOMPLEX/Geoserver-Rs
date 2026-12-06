//! Clean-room best-effort FreeMarker (`.ftl`) → `minijinja` template converter (`MIG-11`, `R6`, `LIC-17`).
//!
//! Public format basis (`LIC-17`, Decision `D-11`, `Apache-2.0 OR MIT`):
//! - Public Apache FreeMarker Template Language (FTL) syntax documentation (`<#list>`, `<#if>`,
//!   `<#elseif>`, `<#else>`, `<#assign>`, `<#-- ... -->`, `${expr}`, `?builtin`, `!default`, `??`).
//! - Public Jinja2 / MiniJinja template syntax (`{% for %}`, `{% if %}`, `{% set %}`, `{# ... #}`,
//!   `{{ expr | filter }}`).
//! - Per `SPEC_REVIEW.md` `R6`, common GetFeatureInfo FTL patterns are translated automatically and
//!   syntax-checked against `minijinja::Environment`, while every untranslatable FTL directive or
//!   built-in is explicitly listed in the migration report as `Unsupported` / `Warning`.

use crate::xml_util::{read_bounded_utf8, relative_display};
use crate::{MigrationFinding, MigrationSeverity};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// One untranslatable FreeMarker directive, macro invocation, or built-in detected during conversion (`R6`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UntranslatableDirective {
    pub line: usize,
    pub directive: String,
    pub reason: String,
}

/// Output of converting a single legacy `.ftl` GetFeatureInfo template into `minijinja` (`MIG-11`, `R6`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConvertedTemplate {
    /// Relative path in the source `data_dir` (e.g. `workspaces/topp/states_shp/states/content.ftl`).
    pub source_path: String,
    /// Suggested target MiniJinja template path (`.html.j2`).
    pub target_path: String,
    /// Original FreeMarker source text.
    pub original_ftl: String,
    /// Converted MiniJinja source text.
    pub converted_minijinja: String,
    /// True if `minijinja::Environment` parsed the converted template with zero syntax errors.
    pub minijinja_syntax_valid: bool,
    /// MiniJinja syntax diagnostic if `minijinja_syntax_valid` is `false`.
    pub minijinja_error: Option<String>,
    /// Explicit list of every untranslatable FreeMarker directive/built-in encountered (`R6`).
    pub untranslatable_directives: Vec<UntranslatableDirective>,
}

struct FtlRegexes {
    comment: Regex,
    list_open: Regex,
    if_open: Regex,
    elseif_open: Regex,
    assign_stmt: Regex,
    local_stmt: Regex,
    interpolation: Regex,
    unsupported_directive: Regex,
    user_macro_call: Regex,
    builtin_replace: Regex,
    builtin_simple: Regex,
    default_expr: Regex,
    exists_expr: Regex,
    loop_index_suffix: Regex,
    loop_has_next_suffix: Regex,
}

fn regexes() -> &'static FtlRegexes {
    static RE: OnceLock<FtlRegexes> = OnceLock::new();
    RE.get_or_init(|| FtlRegexes {
        comment: Regex::new(r"(?s)<#--(.*?)-->").expect("valid static regex"),
        list_open: Regex::new(r"<#list\s+(.+?)\s+as\s+([A-Za-z_][A-Za-z0-9_]*)\s*>")
            .expect("valid static regex"),
        if_open: Regex::new(r"<#if\s+(.+?)>").expect("valid static regex"),
        elseif_open: Regex::new(r"<#elseif\s+(.+?)>").expect("valid static regex"),
        assign_stmt: Regex::new(r"<#assign\s+([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.+?)\s*/?>")
            .expect("valid static regex"),
        local_stmt: Regex::new(r"<#local\s+([A-Za-z_][A-Za-z0-9_]*)\s*=\s*(.+?)\s*/?>")
            .expect("valid static regex"),
        interpolation: Regex::new(r"\$\{([^}]+)\}").expect("valid static regex"),
        unsupported_directive: Regex::new(
            r"</?#(macro|function|import|include|attempt|recover|switch|case|default|recurse|visit|setting|ftl|escape|noescape|compress|break|continue|sep|t|lt|rt|nt|stop|return|global|nested|fallback|autoesc|noautoesc|outputformat)\b[^>]*>",
        )
        .expect("valid static regex"),
        user_macro_call: Regex::new(r"</?@([A-Za-z_][A-Za-z0-9_.-]*)\b[^>]*>")
            .expect("valid static regex"),
        builtin_replace: Regex::new(r"\?replace\(\s*([^,)]+)\s*,\s*([^)]+)\s*\)")
            .expect("valid static regex"),
        builtin_simple: Regex::new(r"\?([A-Za-z_][A-Za-z0-9_]*)(\([^)]*\))?")
            .expect("valid static regex"),
        default_expr: Regex::new(
            r#"([A-Za-z_][A-Za-z0-9_.\[\]'"]*)(!=)|([A-Za-z_][A-Za-z0-9_.\[\]'"]*)!\s*("[^"]*"|'[^']*'|[A-Za-z0-9_.-]+)?"#,
        )
        .expect("valid static regex"),
        exists_expr: Regex::new(r#"([A-Za-z_][A-Za-z0-9_.\[\]'"]*)\?\?"#)
            .expect("valid static regex"),
        loop_index_suffix: Regex::new(r"\b[A-Za-z_][A-Za-z0-9_]*_index\b")
            .expect("valid static regex"),
        loop_has_next_suffix: Regex::new(r"\b[A-Za-z_][A-Za-z0-9_]*_has_next\b")
            .expect("valid static regex"),
    })
}

/// Convert a single FreeMarker `.ftl` template string to `minijinja` syntax and verify compilation (`MIG-11`, `R6`).
#[must_use]
pub fn convert_ftl_to_minijinja(source_path: &str, ftl_source: &str) -> ConvertedTemplate {
    let re = regexes();
    let mut untranslatable = Vec::new();

    // 1. Scan for untranslatable FreeMarker directives & user-defined macro calls line by line
    //    so we report exact 1-based line numbers.
    for (idx, line) in ftl_source.lines().enumerate() {
        let line_no = idx + 1;
        for cap in re.unsupported_directive.captures_iter(line) {
            let full = cap.get(0).map(|m| m.as_str()).unwrap_or_default();
            let name = cap.get(1).map(|m| m.as_str()).unwrap_or("unknown");
            untranslatable.push(UntranslatableDirective {
                line: line_no,
                directive: full.to_owned(),
                reason: format!(
                    "FreeMarker directive '<#{name}>' has no automatic MiniJinja equivalent (R6)"
                ),
            });
        }
        for cap in re.user_macro_call.captures_iter(line) {
            let full = cap.get(0).map(|m| m.as_str()).unwrap_or_default();
            let name = cap.get(1).map(|m| m.as_str()).unwrap_or("macro");
            untranslatable.push(UntranslatableDirective {
                line: line_no,
                directive: full.to_owned(),
                reason: format!(
                    "FreeMarker custom macro invocation '<@{name}>' requires manual migration (R6)"
                ),
            });
        }
    }

    // 2. Apply best-effort structural conversions.
    let mut out = ftl_source.to_owned();

    // Comments: `<#-- ... -->` -> `{# ... #}`
    out = re
        .comment
        .replace_all(&out, |caps: &regex::Captures<'_>| {
            format!("{{#{body}#}}", body = &caps[1])
        })
        .into_owned();

    // `<#noparse>` / `</#noparse>` -> `{% raw %}` / `{% endraw %}`
    out = out.replace("<#noparse>", "{% raw %}");
    out = out.replace("</#noparse>", "{% endraw %}");

    // `<#list seq as item>` -> `{% for item in seq %}` and `</#list>` -> `{% endfor %}`
    out = replace_line_aware(&out, &re.list_open, |caps, line_no| {
        let seq = translate_expression(&caps[1], line_no, &mut untranslatable);
        let item = &caps[2];
        format!("{{% for {item} in {seq} %}}")
    });
    out = out.replace("</#list>", "{% endfor %}");

    // `<#if cond>`, `<#elseif cond>`, `<#else>`, `</#if>`
    out = replace_line_aware(&out, &re.if_open, |caps, line_no| {
        let cond = translate_condition(&caps[1], line_no, &mut untranslatable);
        format!("{{% if {cond} %}}")
    });
    out = replace_line_aware(&out, &re.elseif_open, |caps, line_no| {
        let cond = translate_condition(&caps[1], line_no, &mut untranslatable);
        format!("{{% elif {cond} %}}")
    });
    out = out.replace("<#else>", "{% else %}");
    out = out.replace("</#if>", "{% endif %}");

    // `<#assign x = expr>` & `<#local x = expr>`
    out = replace_line_aware(&out, &re.assign_stmt, |caps, line_no| {
        let expr = translate_expression(&caps[2], line_no, &mut untranslatable);
        format!("{{% set {} = {expr} %}}", &caps[1])
    });
    out = replace_line_aware(&out, &re.local_stmt, |caps, line_no| {
        let expr = translate_expression(&caps[2], line_no, &mut untranslatable);
        format!("{{% set {} = {expr} %}}", &caps[1])
    });

    // Comment out remaining untranslatable directives so MiniJinja doesn't choke on raw `<#...>` tags
    // while keeping a visible `TODO(migrate-ftl)` marker for authors.
    out = re
        .unsupported_directive
        .replace_all(&out, |caps: &regex::Captures<'_>| {
            format!("{{# UNTRANSLATABLE FTL: {} #}}", &caps[0])
        })
        .into_owned();
    out = re
        .user_macro_call
        .replace_all(&out, |caps: &regex::Captures<'_>| {
            format!("{{# UNTRANSLATABLE FTL MACRO: {} #}}", &caps[0])
        })
        .into_owned();

    // Translate `${...}` interpolations line by line to preserve accurate line numbers for unsupported built-ins.
    let mut converted_lines = Vec::new();
    for (idx, line) in out.lines().enumerate() {
        let line_no = idx + 1;
        let replaced = re.interpolation.replace_all(line, |caps: &regex::Captures<'_>| {
            let expr = translate_expression(&caps[1], line_no, &mut untranslatable);
            format!("{{{{ {expr} }}}}")
        });
        converted_lines.push(replaced.into_owned());
    }
    let converted = converted_lines.join("\n");

    // 3. Validate converted output directly with `minijinja::Environment`!
    let mut env = minijinja::Environment::new();
    let (minijinja_syntax_valid, minijinja_error) = match env.add_template("migrated", &converted) {
        Ok(()) => (true, None),
        Err(err) => (false, Some(err.to_string())),
    };

    let target_path = if let Some(stem) = source_path.strip_suffix(".ftl") {
        format!("{stem}.html.j2")
    } else {
        format!("{source_path}.j2")
    };

    ConvertedTemplate {
        source_path: source_path.to_owned(),
        target_path,
        original_ftl: ftl_source.to_owned(),
        converted_minijinja: converted,
        minijinja_syntax_valid,
        minijinja_error,
        untranslatable_directives: untranslatable,
    }
}

fn replace_line_aware<F>(input: &str, re: &Regex, mut replacer: F) -> String
where
    F: FnMut(&regex::Captures<'_>, usize) -> String,
{
    let mut lines = Vec::new();
    for (idx, line) in input.lines().enumerate() {
        let line_no = idx + 1;
        let replaced = re.replace_all(line, |caps: &regex::Captures<'_>| replacer(caps, line_no));
        lines.push(replaced.into_owned());
    }
    lines.join("\n")
}

fn translate_condition(
    raw: &str,
    line_no: usize,
    untranslatable: &mut Vec<UntranslatableDirective>,
) -> String {
    let mut expr = translate_expression(raw, line_no, untranslatable);
    // Convert FreeMarker boolean & comparison aliases to Jinja2 operators.
    expr = expr.replace("&&", " and ").replace("||", " or ");
    // Replace word-bounded `gt`/`gte`/`lt`/`lte`.
    for (ftl_op, j2_op) in [
        (" gte ", " >= "),
        (" gt ", " > "),
        (" lte ", " <= "),
        (" lt ", " < "),
    ] {
        expr = expr.replace(ftl_op, j2_op);
    }
    if let Some(rest) = expr.trim().strip_prefix('!') {
        if !rest.starts_with('=') {
            return format!("not ({})", rest.trim());
        }
    }
    expr.trim().to_owned()
}

fn translate_expression(
    raw: &str,
    line_no: usize,
    untranslatable: &mut Vec<UntranslatableDirective>,
) -> String {
    let re = regexes();
    let mut expr = raw.trim().to_owned();

    // Legacy FreeMarker loop suffixes `item_index` -> `loop.index0`, `item_has_next` -> `(not loop.last)`.
    expr = re
        .loop_index_suffix
        .replace_all(&expr, "loop.index0")
        .into_owned();
    expr = re
        .loop_has_next_suffix
        .replace_all(&expr, "(not loop.last)")
        .into_owned();

    // Existence check `x??` -> `(x is defined and x is not none)`
    expr = re
        .exists_expr
        .replace_all(&expr, |caps: &regex::Captures<'_>| {
            let ident = &caps[1];
            format!("({ident} is defined and {ident} is not none)")
        })
        .into_owned();

    // Default value operator `x!"fallback"` or `x!` -> `x | default("fallback")`
    // (explicitly preserves `!=` inequality comparisons untouched).
    expr = re
        .default_expr
        .replace_all(&expr, |caps: &regex::Captures<'_>| {
            if caps.get(2).is_some() {
                caps[0].to_owned()
            } else {
                let ident = caps.get(3).map(|m| m.as_str()).unwrap_or_default();
                let fallback = caps.get(4).map(|m| m.as_str()).unwrap_or("\"\"");
                format!("{ident} | default({fallback})")
            }
        })
        .into_owned();

    // Built-in `?replace(a, b)` -> `| replace(a, b)`
    expr = re
        .builtin_replace
        .replace_all(&expr, |caps: &regex::Captures<'_>| {
            format!(" | replace({}, {})", caps[1].trim(), caps[2].trim())
        })
        .into_owned();

    // Remaining FreeMarker `?builtin` invocations
    expr = re
        .builtin_simple
        .replace_all(&expr, |caps: &regex::Captures<'_>| {
            let bname = &caps[1];
            let args = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            match (bname, args.is_empty()) {
                ("html" | "xhtml", true) => " | escape".to_owned(),
                ("upper_case", true) => " | upper".to_owned(),
                ("lower_case", true) => " | lower".to_owned(),
                ("cap_first", true) => " | capitalize".to_owned(),
                ("trim", true) => " | trim".to_owned(),
                ("size" | "length", true) => " | length".to_owned(),
                ("first", true) => " | first".to_owned(),
                ("last", true) => " | last".to_owned(),
                ("reverse", true) => " | reverse".to_owned(),
                ("sort", true) => " | sort".to_owned(),
                ("string" | "c", true) => " | string".to_owned(),
                ("int", true) => " | int".to_owned(),
                ("float" | "number", true) => " | float".to_owned(),
                ("index", true) => " | default(loop.index0)".to_owned(),
                ("is_last", true) => " == loop.last".to_owned(),
                ("is_first", true) => " == loop.first".to_owned(),
                _ => {
                    if line_no > 0 {
                        untranslatable.push(UntranslatableDirective {
                            line: line_no,
                            directive: format!("?{bname}{args}"),
                            reason: format!(
                                "FreeMarker built-in '?{bname}{args}' has no automatic MiniJinja translation (R6)"
                            ),
                        });
                    }
                    // Strip the `?builtin` syntax so the surrounding template stays inspectable.
                    String::new()
                }
            }
        })
        .into_owned();

    expr.trim().to_owned()
}

/// Recursively discover and convert all `.ftl` templates under `data_dir` (`MIG-11`, `R6`).
pub fn discover_and_convert_ftl_templates(
    data_dir: &Path,
    findings: &mut Vec<MigrationFinding>,
) -> Vec<ConvertedTemplate> {
    let mut ftl_paths = Vec::new();
    collect_ftl_files(data_dir, 0, &mut ftl_paths);
    ftl_paths.sort();

    let mut converted_list = Vec::with_capacity(ftl_paths.len());
    for path in ftl_paths {
        let rel = relative_display(data_dir, &path);
        let entity = format!("template:{rel}");
        let raw = match read_bounded_utf8(&path) {
            Ok(s) => s,
            Err(err) => {
                findings.push(MigrationFinding {
                    severity: MigrationSeverity::Warning,
                    source_path: rel,
                    entity,
                    message: format!("failed to read FreeMarker template: {err}"),
                });
                continue;
            }
        };

        let result = convert_ftl_to_minijinja(&rel, &raw);
        for item in &result.untranslatable_directives {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Unsupported,
                source_path: rel.clone(),
                entity: entity.clone(),
                message: format!(
                    "line {}: untranslatable FreeMarker '{}' — {}",
                    item.line, item.directive, item.reason
                ),
            });
        }
        if !result.minijinja_syntax_valid {
            findings.push(MigrationFinding {
                severity: MigrationSeverity::Warning,
                source_path: rel.clone(),
                entity: entity.clone(),
                message: format!(
                    "converted MiniJinja template requires manual syntax fix: {}",
                    result
                        .minijinja_error
                        .as_deref()
                        .unwrap_or("syntax error")
                ),
            });
        }
        converted_list.push(result);
    }

    converted_list
}

fn collect_ftl_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    // Guard against cyclic symlinks / deep directory trees.
    if depth > 12 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            // Skip tile caches / logs / security directories.
            let name = entry.file_name();
            let name_s = name.to_string_lossy();
            if matches!(
                name_s.as_ref(),
                "logs" | "gwc" | "gwc-layers" | "security" | "temp" | "tmp"
            ) {
                continue;
            }
            collect_ftl_files(&p, depth + 1, out);
        } else if p.is_file()
            && p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("ftl"))
        {
            out.push(p);
        }
    }
}

//! Contract spec v1: the single source of truth for what a contract may say.
//!
//! The allowed sections, keys, rules and rule parameters live in
//! `spec/v1/rules.json`, which is shared byte-for-byte with the Python
//! package. [`check`] walks a parsed TOML document against that table and
//! returns every problem it finds, each with a stable `code`, a `path` into
//! the document and, for misspellings, a "did you mean" suggestion.
//!
//! Strictness is the point: a typo such as `destinaton` or `valeus` must be
//! an error, never a silently ignored key.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The raw spec table, embedded at compile time.
pub const RULES_JSON: &str = include_str!("../../spec/v1/rules.json");

/// The only contract spec version this build understands.
pub const SPEC_VERSION: i64 = 1;

#[derive(Debug, Deserialize)]
struct SpecDef {
    spec: i64,
    sections: BTreeMap<String, SectionDef>,
    rules: BTreeMap<String, RuleDef>,
}

#[derive(Debug, Deserialize)]
struct SectionDef {
    kind: String,
    #[serde(default)]
    required: bool,
    keys: BTreeMap<String, KeyDef>,
}

#[derive(Debug, Deserialize)]
struct KeyDef {
    #[serde(rename = "type")]
    ty: String,
    #[serde(default)]
    required: bool,
    #[serde(default)]
    level: Option<String>,
    #[serde(default, rename = "enum")]
    allowed: Option<Vec<String>>,
    #[serde(default)]
    minimum: Option<f64>,
    #[serde(default)]
    maximum: Option<f64>,
    #[serde(default, rename = "exclusiveMinimum")]
    exclusive_minimum: Option<f64>,
    #[serde(default, rename = "const")]
    constant: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct RuleDef {
    levels: Vec<String>,
    params: BTreeMap<String, KeyDef>,
    #[serde(default)]
    ordered: Option<(String, String)>,
}

fn spec() -> &'static SpecDef {
    static SPEC: OnceLock<SpecDef> = OnceLock::new();
    SPEC.get_or_init(|| {
        let s: SpecDef = serde_json::from_str(RULES_JSON).expect("embedded rules.json is valid");
        assert_eq!(s.spec, SPEC_VERSION, "embedded rules.json spec version");
        s
    })
}

/// One problem found in a contract.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpecError {
    /// Stable machine-readable code: `unknown_key`, `missing_key`,
    /// `wrong_type`, `unknown_rule`, `rule_not_allowed_here`,
    /// `unsupported_spec` or `invalid_value`.
    pub code: String,
    /// Where in the document, e.g. `columns[0].validation[1].values`.
    pub path: String,
    /// Human-readable explanation.
    pub message: String,
    /// Closest valid name when the problem looks like a typo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
}

impl std::fmt::Display for SpecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.path, self.message)?;
        if let Some(s) = &self.suggestion {
            write!(f, " (did you mean `{}`?)", s)?;
        }
        Ok(())
    }
}

struct Checker {
    errors: Vec<SpecError>,
}

impl Checker {
    fn push(&mut self, code: &str, path: &str, message: String, suggestion: Option<String>) {
        self.errors.push(SpecError {
            code: code.to_string(),
            path: path.to_string(),
            message,
            suggestion,
        });
    }

    fn unknown<'a>(
        &mut self,
        code: &str,
        what: &str,
        path: &str,
        name: &str,
        candidates: impl Iterator<Item = &'a String>,
    ) {
        let suggestion = suggest(name, candidates);
        self.push(
            code,
            path,
            format!("unknown {} `{}`", what, name),
            suggestion,
        );
    }
}

/// Check a parsed contract document against spec v1.
///
/// Returns every problem found, sorted by path then code. An empty vector
/// means the contract is valid.
pub fn check(doc: &toml::Value) -> Vec<SpecError> {
    let spec = spec();
    let mut c = Checker { errors: Vec::new() };

    let Some(root) = doc.as_table() else {
        c.push(
            "wrong_type",
            "",
            "contract must be a TOML table".into(),
            None,
        );
        return c.errors;
    };

    for (name, value) in root {
        let Some(section) = spec.sections.get(name) else {
            c.unknown("unknown_key", "section", name, name, spec.sections.keys());
            continue;
        };
        match section.kind.as_str() {
            "table" => match value.as_table() {
                Some(t) => check_table(&mut c, name, t, &section.keys),
                None => c.push(
                    "wrong_type",
                    name,
                    format!("`{}` must be a table", name),
                    None,
                ),
            },
            "array" => match value.as_array() {
                Some(items) => {
                    for (i, item) in items.iter().enumerate() {
                        let path = format!("{}[{}]", name, i);
                        match item.as_table() {
                            Some(t) => check_table(&mut c, &path, t, &section.keys),
                            None => c.push(
                                "wrong_type",
                                &path,
                                format!("each `{}` entry must be a table", name),
                                None,
                            ),
                        }
                    }
                }
                None => c.push(
                    "wrong_type",
                    name,
                    format!("`{}` must be an array of tables ([[{}]])", name, name),
                    None,
                ),
            },
            other => unreachable!("rules.json section kind {other}"),
        }
    }

    for (name, section) in &spec.sections {
        if section.required && !root.contains_key(name) {
            c.push(
                "missing_key",
                name,
                format!("missing required section `{}`", name),
                None,
            );
        }
    }

    c.errors
        .sort_by(|a, b| (&a.path, &a.code).cmp(&(&b.path, &b.code)));
    c.errors
}

fn join(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_string()
    } else {
        format!("{}.{}", base, key)
    }
}

fn check_table(
    c: &mut Checker,
    base: &str,
    table: &toml::map::Map<String, toml::Value>,
    keys: &BTreeMap<String, KeyDef>,
) {
    for (k, v) in table {
        let path = join(base, k);
        match keys.get(k) {
            Some(def) => check_value(c, &path, v, def),
            None => c.unknown("unknown_key", "key", &path, k, keys.keys()),
        }
    }
    for (k, def) in keys {
        if def.required && !table.contains_key(k) {
            c.push(
                "missing_key",
                &join(base, k),
                format!("missing required key `{}`", k),
                None,
            );
        }
    }
}

fn as_number(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Integer(i) => Some(*i as f64),
        toml::Value::Float(f) => Some(*f),
        _ => None,
    }
}

fn check_value(c: &mut Checker, path: &str, v: &toml::Value, def: &KeyDef) {
    let type_ok = match def.ty.as_str() {
        "string" => v.is_str(),
        "integer" => v.is_integer(),
        "number" => as_number(v).is_some(),
        "string[]" => v.as_array().is_some_and(|a| a.iter().all(|x| x.is_str())),
        "rules" => {
            match v.as_array() {
                Some(items) => {
                    let level = def.level.as_deref().unwrap_or("column");
                    for (i, item) in items.iter().enumerate() {
                        check_rule(c, &format!("{}[{}]", path, i), item, level);
                    }
                }
                None => c.push(
                    "wrong_type",
                    path,
                    "expected an array of rules".into(),
                    None,
                ),
            }
            return;
        }
        other => unreachable!("rules.json key type {other}"),
    };
    if !type_ok {
        let want = match def.ty.as_str() {
            "string[]" => "an array of strings",
            "integer" => "an integer",
            "number" => "a number",
            _ => "a string",
        };
        c.push("wrong_type", path, format!("expected {}", want), None);
        return;
    }

    if let Some(expected) = def.constant {
        if v.as_integer() != Some(expected) {
            c.push(
                "unsupported_spec",
                path,
                format!(
                    "this version of pipe-audit supports spec = {}, found {}",
                    expected, v
                ),
                None,
            );
        }
        return;
    }

    if let (Some(allowed), Some(s)) = (&def.allowed, v.as_str()) {
        if !allowed.iter().any(|a| a == s) {
            let suggestion = suggest(s, allowed.iter());
            c.push(
                "invalid_value",
                path,
                format!("`{}` is not one of: {}", s, allowed.join(", ")),
                suggestion,
            );
        }
    }

    if let Some(n) = as_number(v) {
        if let Some(min) = def.minimum {
            if n < min {
                c.push("invalid_value", path, format!("must be >= {}", min), None);
            }
        }
        if let Some(max) = def.maximum {
            if n > max {
                c.push("invalid_value", path, format!("must be <= {}", max), None);
            }
        }
        if let Some(min) = def.exclusive_minimum {
            if n <= min {
                c.push("invalid_value", path, format!("must be > {}", min), None);
            }
        }
    }
}

fn check_rule(c: &mut Checker, path: &str, item: &toml::Value, level: &str) {
    let spec = spec();
    let Some(t) = item.as_table() else {
        c.push(
            "wrong_type",
            path,
            "each rule must be a table such as { rule = \"not_null\" }".into(),
            None,
        );
        return;
    };
    let rule_path = join(path, "rule");
    let name = match t.get("rule") {
        Some(toml::Value::String(s)) => s.as_str(),
        Some(_) => {
            c.push("wrong_type", &rule_path, "expected a string".into(), None);
            return;
        }
        None => {
            c.push(
                "missing_key",
                &rule_path,
                "missing required key `rule`".into(),
                None,
            );
            return;
        }
    };
    let Some(def) = spec.rules.get(name) else {
        c.unknown("unknown_rule", "rule", &rule_path, name, spec.rules.keys());
        return;
    };
    if !def.levels.iter().any(|l| l == level) {
        c.push(
            "rule_not_allowed_here",
            &rule_path,
            format!(
                "rule `{}` applies to {} level, not {} level",
                name,
                def.levels.join(" or "),
                level
            ),
            None,
        );
        return;
    }

    for (k, v) in t {
        if k == "rule" {
            continue;
        }
        let p = join(path, k);
        match def.params.get(k) {
            Some(pd) => check_value(c, &p, v, pd),
            None => c.unknown("unknown_key", "parameter", &p, k, def.params.keys()),
        }
    }
    for (k, pd) in &def.params {
        if pd.required && !t.contains_key(k) {
            c.push(
                "missing_key",
                &join(path, k),
                format!("rule `{}` requires `{}`", name, k),
                None,
            );
        }
    }
    if let Some((lo, hi)) = &def.ordered {
        if let (Some(a), Some(b)) = (t.get(lo).and_then(as_number), t.get(hi).and_then(as_number)) {
            if a > b {
                c.push(
                    "invalid_value",
                    &join(path, hi),
                    format!("`{}` ({}) must be >= `{}` ({})", hi, b, lo, a),
                    None,
                );
            }
        }
    }
}

/// Levenshtein edit distance.
fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1; b.len() + 1];
        for (j, cb) in b.iter().enumerate() {
            let cost = usize::from(ca != *cb);
            cur[j + 1] = (prev[j] + cost).min(prev[j + 1] + 1).min(cur[j] + 1);
        }
        prev = cur;
    }
    prev[b.len()]
}

/// Closest candidate within max(2, len/3) edits; ties go to the
/// alphabetically first candidate so both implementations agree.
fn suggest<'a>(name: &str, candidates: impl Iterator<Item = &'a String>) -> Option<String> {
    let limit = std::cmp::max(2, name.chars().count() / 3);
    let mut best: Option<(usize, &String)> = None;
    for cand in candidates {
        let d = distance(name, cand);
        if d > limit {
            continue;
        }
        match best {
            Some((bd, bc)) if (bd, bc) <= (d, cand) => {}
            _ => best = Some((d, cand)),
        }
    }
    best.map(|(_, c)| c.clone())
}

/// JSON Schema (draft 2020-12) for spec v1, generated from `rules.json`.
///
/// Editors can use it for completion and inline errors. It is stricter
/// than nothing but looser than [`check`] in one way: JSON Schema cannot
/// express "max >= min", so that check exists only in `check`.
pub fn json_schema() -> serde_json::Value {
    use serde_json::{Map, Value, json};
    let spec = spec();

    fn key_schema(def: &KeyDef) -> Value {
        let mut m = Map::new();
        match def.ty.as_str() {
            "string" => {
                m.insert("type".into(), json!("string"));
            }
            "integer" => {
                m.insert("type".into(), json!("integer"));
            }
            "number" => {
                m.insert("type".into(), json!("number"));
            }
            "string[]" => {
                m.insert("type".into(), json!("array"));
                m.insert("items".into(), json!({"type": "string"}));
            }
            "rules" => {
                let level = def.level.as_deref().unwrap_or("column");
                m.insert("type".into(), json!("array"));
                m.insert(
                    "items".into(),
                    json!({"$ref": format!("#/$defs/{}_rule", level)}),
                );
            }
            _ => {}
        }
        if let Some(e) = &def.allowed {
            m.insert("enum".into(), json!(e));
        }
        if let Some(v) = def.minimum {
            m.insert("minimum".into(), json!(v));
        }
        if let Some(v) = def.maximum {
            m.insert("maximum".into(), json!(v));
        }
        if let Some(v) = def.exclusive_minimum {
            m.insert("exclusiveMinimum".into(), json!(v));
        }
        if let Some(v) = def.constant {
            m.insert("const".into(), json!(v));
        }
        Value::Object(m)
    }

    fn object(keys: &BTreeMap<String, KeyDef>, extra: Option<(&str, Value)>) -> Value {
        let mut props = Map::new();
        let mut required: Vec<String> = Vec::new();
        if let Some((k, v)) = extra {
            props.insert(k.to_string(), v);
            required.push(k.to_string());
        }
        for (k, d) in keys {
            props.insert(k.clone(), key_schema(d));
            if d.required {
                required.push(k.clone());
            }
        }
        json!({
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false
        })
    }

    let mut defs = Map::new();
    for level in ["column", "file"] {
        let variants: Vec<Value> = spec
            .rules
            .iter()
            .filter(|(_, r)| r.levels.iter().any(|l| l == level))
            .map(|(name, r)| object(&r.params, Some(("rule", json!({"const": name})))))
            .collect();
        defs.insert(format!("{}_rule", level), json!({"oneOf": variants}));
    }

    let mut props = Map::new();
    let mut required = Vec::new();
    for (name, s) in &spec.sections {
        let obj = object(&s.keys, None);
        let schema = if s.kind == "array" {
            json!({"type": "array", "items": obj})
        } else {
            obj
        };
        props.insert(name.clone(), schema);
        if s.required {
            required.push(name.clone());
        }
    }

    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$id": "https://github.com/lokryn-llc/pipe-audit/spec/v1/contract.schema.json",
        "title": "Pipe Audit contract, spec v1",
        "type": "object",
        "properties": props,
        "required": required,
        "additionalProperties": false,
        "$defs": defs
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn errs(src: &str) -> Vec<SpecError> {
        check(&toml::from_str(src).unwrap())
    }

    #[test]
    fn distance_basics() {
        assert_eq!(distance("valeus", "values"), 2);
        assert_eq!(distance("", "abc"), 3);
        assert_eq!(distance("same", "same"), 0);
    }

    #[test]
    fn minimal_contract_is_valid() {
        assert!(errs("[contract]\nname='a'\nversion='1'\n").is_empty());
    }

    #[test]
    fn typo_in_section_suggests() {
        let e = errs("[contract]\nname='a'\nversion='1'\n[destinaton]\ntype='local'\n");
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].code, "unknown_key");
        assert_eq!(e[0].suggestion.as_deref(), Some("destination"));
    }

    #[test]
    fn spec_two_is_rejected() {
        let e = errs("[contract]\nname='a'\nversion='1'\nspec=2\n");
        assert_eq!(e[0].code, "unsupported_spec");
    }

    #[test]
    fn schema_is_object() {
        let s = json_schema();
        assert_eq!(s["additionalProperties"], serde_json::json!(false));
        assert!(s["$defs"]["column_rule"]["oneOf"].as_array().unwrap().len() >= 15);
    }
}

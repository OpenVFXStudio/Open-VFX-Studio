//! Checks tool arguments against the tool's input schema (the JSON Schema subset `tools.json` uses) the way the TS
//! server's zod parse did, with zod's issue texts (`Required at db`, `String must contain at least 1 character(s) at
//! item`), joined one per line.
use serde_json::{Map, Value};

fn js_num(n: &Value) -> String {
    match n.as_f64() {
        Some(f) => ovs_media::js::js_num(f),
        None => n.to_string(),
    }
}

fn type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// zod's dotted path: `a`, `a.b`, `a[0]`.
fn dot_path(path: &[String]) -> String {
    let mut s = String::new();
    for (i, seg) in path.iter().enumerate() {
        if i > 0 && !seg.starts_with('[') {
            s.push('.');
        }
        s.push_str(seg);
    }
    s
}

struct Check<'a> {
    root: &'a Value,
    issues: Vec<(String, Vec<String>)>,
}

impl Check<'_> {
    /// `{"$ref": "#/properties/x"}` → the schema it names.
    fn resolve<'s>(&'s self, s: &'s Value) -> &'s Value {
        match s.get("$ref").and_then(Value::as_str) {
            Some(r) => r
                .strip_prefix('#')
                .and_then(|p| self.root.pointer(p))
                .unwrap_or(s),
            None => s,
        }
    }

    fn issue(&mut self, msg: String, path: &[String]) {
        self.issues.push((msg, path.to_vec()));
    }

    fn value(&mut self, schema: &Value, v: &Value, path: &mut Vec<String>) {
        let schema = self.resolve(schema).clone();
        if let Some(options) = schema.get("enum").and_then(Value::as_array) {
            let expected = options
                .iter()
                .map(|o| format!("'{}'", o.as_str().unwrap_or_default()))
                .collect::<Vec<_>>()
                .join(" | ");
            match v {
                Value::String(s) if options.iter().any(|o| o.as_str() == Some(s)) => {}
                Value::String(s) => self.issue(
                    format!("Invalid enum value. Expected {expected}, received '{s}'"),
                    path,
                ),
                other => self.issue(
                    format!("Expected {expected}, received {}", type_name(other)),
                    path,
                ),
            }
            return;
        }
        match schema.get("type").and_then(Value::as_str) {
            Some("string") => match v {
                Value::String(s) => {
                    if let Some(n) = schema.get("minLength").and_then(Value::as_u64)
                        && (s.encode_utf16().count() as u64) < n
                    {
                        self.issue(
                            format!("String must contain at least {n} character(s)"),
                            path,
                        );
                    }
                }
                other => self.expected("string", other, path),
            },
            Some(t @ ("number" | "integer")) => match v.as_f64() {
                Some(f) => {
                    if t == "integer" && f.fract() != 0.0 {
                        self.issue("Expected integer, received float".to_string(), path);
                    }
                    if let Some(m) = schema.get("minimum")
                        && f < m.as_f64().unwrap_or(f64::MIN)
                    {
                        self.issue(
                            format!("Number must be greater than or equal to {}", js_num(m)),
                            path,
                        );
                    }
                    if let Some(m) = schema.get("exclusiveMinimum")
                        && f <= m.as_f64().unwrap_or(f64::MIN)
                    {
                        self.issue(format!("Number must be greater than {}", js_num(m)), path);
                    }
                    if let Some(m) = schema.get("maximum")
                        && f > m.as_f64().unwrap_or(f64::MAX)
                    {
                        self.issue(
                            format!("Number must be less than or equal to {}", js_num(m)),
                            path,
                        );
                    }
                }
                None => self.expected("number", v, path),
            },
            Some("boolean") => {
                if !v.is_boolean() {
                    self.expected("boolean", v, path)
                }
            }
            Some("array") => match v {
                Value::Array(items) => {
                    if let Some(n) = schema.get("minItems").and_then(Value::as_u64)
                        && (items.len() as u64) < n
                    {
                        self.issue(format!("Array must contain at least {n} element(s)"), path);
                    }
                    if let Some(n) = schema.get("maxItems").and_then(Value::as_u64)
                        && (items.len() as u64) > n
                    {
                        self.issue(format!("Array must contain at most {n} element(s)"), path);
                    }
                    if let Some(item_schema) = schema.get("items") {
                        for (i, it) in items.iter().enumerate() {
                            path.push(format!("[{i}]"));
                            self.value(item_schema, it, path);
                            path.pop();
                        }
                    }
                }
                other => self.expected("array", other, path),
            },
            Some("object") => match v {
                Value::Object(m) => self.object(&schema, m, path),
                other => self.expected("object", other, path),
            },
            _ => {}
        }
    }

    fn expected(&mut self, want: &str, got: &Value, path: &[String]) {
        self.issue(
            format!("Expected {want}, received {}", type_name(got)),
            path,
        );
    }

    fn object(&mut self, schema: &Value, m: &Map<String, Value>, path: &mut Vec<String>) {
        let Some(props) = schema.get("properties").and_then(Value::as_object) else {
            return;
        };
        let required: Vec<&str> = schema
            .get("required")
            .and_then(Value::as_array)
            .map(|r| r.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        for (key, prop) in props {
            path.push(key.clone());
            match m.get(key) {
                None => {
                    if required.contains(&key.as_str()) {
                        self.issue("Required".into(), path);
                    }
                }
                Some(v) => self.value(prop, v, path),
            }
            path.pop();
        }
    }
}

/// The items of array property `at` of the object `schema`, checked strictly: where the item schema says
/// `additionalProperties: false`, a key it does not name is refused with zod's strict issue
/// (`Unrecognized key(s) in object: 'weight' at addons[0]`). [`validate`] leaves unknown keys alone, as the TS server's
/// zod objects stripped them; this is for the places where an unknown key would silently change what runs (generate's
/// add-on entries: `weight` for `strength`).
pub fn strict_items(schema: &Value, args: &Map<String, Value>, at: &str) -> Result<(), String> {
    let Some(items) = schema.pointer(&format!("/properties/{at}/items")) else {
        return Ok(());
    };
    if items.get("additionalProperties") != Some(&Value::Bool(false)) {
        return Ok(());
    }
    let known = items.get("properties").and_then(Value::as_object);
    let mut issues = Vec::new();
    for (i, it) in args
        .get(at)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let Some(o) = it.as_object() else { continue };
        let unknown: Vec<String> = o
            .keys()
            .filter(|k| known.is_none_or(|p| !p.contains_key(*k)))
            .map(|k| format!("'{k}'"))
            .collect();
        if !unknown.is_empty() {
            issues.push(format!(
                "Unrecognized key(s) in object: {} at {at}[{i}]",
                unknown.join(", ")
            ));
        }
    }
    if issues.is_empty() {
        Ok(())
    } else {
        Err(issues.join("\n"))
    }
}

/// `Ok` when `args` fit the object `schema`; else zod's issue lines (`<message> at <path>`).
pub fn validate(schema: &Value, args: &Map<String, Value>) -> Result<(), String> {
    let mut c = Check {
        root: schema,
        issues: Vec::new(),
    };
    c.object(schema, args, &mut Vec::new());
    if c.issues.is_empty() {
        return Ok(());
    }
    Err(c
        .issues
        .iter()
        .map(|(m, p)| {
            if p.is_empty() {
                m.clone()
            } else {
                format!("{m} at {}", dot_path(p))
            }
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

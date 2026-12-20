//! JSON values that keep the order of object keys, written the way Python's `json.dumps` writes them.
//!
//! The prototype builds every request, record and event as a Python dict; keeping the key order and the separators makes
//! the two implementations produce the same bytes.

use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};

use crate::text::float_repr;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Result<Json, String> {
        serde_json::from_str(text).map_err(|e| e.to_string())
    }

    pub fn parse_bytes(bytes: &[u8]) -> Result<Json, String> {
        serde_json::from_slice(bytes).map_err(|e| e.to_string())
    }

    /// An object from key/value pairs, in the order given.
    pub fn obj<K: Into<String>>(pairs: impl IntoIterator<Item = (K, Json)>) -> Json {
        Json::Obj(pairs.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    /// `{}`
    pub fn empty() -> Json {
        Json::Obj(Vec::new())
    }

    pub fn arr(items: impl IntoIterator<Item = Json>) -> Json {
        Json::Arr(items.into_iter().collect())
    }

    /// `dict.get(key)`: None when the key is absent or this is not an object. A JSON null is returned as `Some(Null)`.
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(pairs) => pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// `key in dict`
    pub fn has(&self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// `dict[key] = value`: replaces the value in place or appends the key.
    pub fn set(&mut self, key: &str, value: Json) {
        if let Json::Obj(pairs) = self {
            match pairs.iter_mut().find(|(k, _)| k == key) {
                Some(slot) => slot.1 = value,
                None => pairs.push((key.to_string(), value)),
            }
        }
    }

    /// The value under `key` when it is a string.
    pub fn str_at(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Json::as_str)
    }

    /// The value under `key` when it is a number.
    pub fn num_at(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(Json::as_f64)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Int(i) => Some(*i as f64),
            Json::Float(f) => Some(*f),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Json::Int(i) => Some(*i),
            Json::Float(f) if f.fract() == 0.0 => Some(*f as i64),
            _ => None,
        }
    }

    /// The items of an array; empty for anything else.
    pub fn items(&self) -> &[Json] {
        match self {
            Json::Arr(v) => v,
            _ => &[],
        }
    }

    /// Python truthiness: null, false, 0, "" and empty containers are false.
    pub fn truthy(&self) -> bool {
        match self {
            Json::Null => false,
            Json::Bool(b) => *b,
            Json::Int(i) => *i != 0,
            Json::Float(f) => *f != 0.0,
            Json::Str(s) => !s.is_empty(),
            Json::Arr(v) => !v.is_empty(),
            Json::Obj(v) => !v.is_empty(),
        }
    }

    /// Python's `str(value)` for strings, numbers, booleans and None. Containers are written as JSON (Python would
    /// write its own repr; the prototype never formats a container this way on a path that matters).
    pub fn py_str(&self) -> String {
        match self {
            Json::Null => "None".into(),
            Json::Bool(true) => "True".into(),
            Json::Bool(false) => "False".into(),
            Json::Int(i) => i.to_string(),
            Json::Float(f) => float_repr(*f),
            Json::Str(s) => s.clone(),
            _ => self.dumps(false),
        }
    }

    /// `json.dumps(value, ensure_ascii=...)` with Python's default separators.
    pub fn dumps(&self, ensure_ascii: bool) -> String {
        let mut out = String::new();
        self.write(&mut out, ensure_ascii);
        out
    }

    fn write(&self, out: &mut String, ascii: bool) {
        match self {
            Json::Null => out.push_str("null"),
            Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Json::Int(i) => out.push_str(&i.to_string()),
            Json::Float(f) if f.is_nan() => out.push_str("NaN"),
            Json::Float(f) if f.is_infinite() => out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" }),
            Json::Float(f) => out.push_str(&float_repr(*f)),
            Json::Str(s) => write_str(out, s, ascii),
            Json::Arr(items) => {
                out.push('[');
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    v.write(out, ascii);
                }
                out.push(']');
            }
            Json::Obj(pairs) => {
                out.push('{');
                for (i, (k, v)) in pairs.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    write_str(out, k, ascii);
                    out.push_str(": ");
                    v.write(out, ascii);
                }
                out.push('}');
            }
        }
    }
}

fn write_str(out: &mut String, s: &str, ascii: bool) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (ascii && !c.is_ascii()) => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{:04x}", u));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Python's `a == b` for two optional values: a missing key and null are both None; 1 equals 1.0.
pub fn py_eq(a: Option<&Json>, b: Option<&Json>) -> bool {
    match (a.unwrap_or(&Json::Null), b.unwrap_or(&Json::Null)) {
        (Json::Int(x), Json::Float(y)) | (Json::Float(y), Json::Int(x)) => *x as f64 == *y,
        (x, y) => x == y,
    }
}

/// Python's `a or b or ...` over optional values: the first truthy one.
pub fn first_truthy<'a>(candidates: &[Option<&'a Json>]) -> Option<&'a Json> {
    candidates.iter().copied().flatten().find(|v| v.truthy())
}

impl From<&str> for Json {
    fn from(s: &str) -> Json {
        Json::Str(s.to_string())
    }
}

impl From<String> for Json {
    fn from(s: String) -> Json {
        Json::Str(s)
    }
}

impl From<bool> for Json {
    fn from(b: bool) -> Json {
        Json::Bool(b)
    }
}

impl From<i64> for Json {
    fn from(i: i64) -> Json {
        Json::Int(i)
    }
}

impl From<usize> for Json {
    fn from(i: usize) -> Json {
        Json::Int(i as i64)
    }
}

impl From<f64> for Json {
    fn from(f: f64) -> Json {
        Json::Float(f)
    }
}

impl<T: Into<Json>> From<Option<T>> for Json {
    fn from(v: Option<T>) -> Json {
        v.map_or(Json::Null, Into::into)
    }
}

impl<'de> Deserialize<'de> for Json {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Json, D::Error> {
        struct V;

        impl<'de> Visitor<'de> for V {
            type Value = Json;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON value")
            }

            fn visit_unit<E>(self) -> Result<Json, E> {
                Ok(Json::Null)
            }

            fn visit_bool<E>(self, v: bool) -> Result<Json, E> {
                Ok(Json::Bool(v))
            }

            fn visit_i64<E>(self, v: i64) -> Result<Json, E> {
                Ok(Json::Int(v))
            }

            fn visit_u64<E>(self, v: u64) -> Result<Json, E> {
                Ok(i64::try_from(v).map_or(Json::Float(v as f64), Json::Int))
            }

            fn visit_f64<E>(self, v: f64) -> Result<Json, E> {
                Ok(Json::Float(v))
            }

            fn visit_str<E>(self, v: &str) -> Result<Json, E> {
                Ok(Json::Str(v.to_string()))
            }

            fn visit_string<E>(self, v: String) -> Result<Json, E> {
                Ok(Json::Str(v))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Json, A::Error> {
                let mut items = Vec::new();
                while let Some(v) = seq.next_element()? {
                    items.push(v);
                }
                Ok(Json::Arr(items))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Json, A::Error> {
                let mut out = Json::Obj(Vec::new());
                while let Some((k, v)) = map.next_entry::<String, Json>()? {
                    out.set(&k, v); // a repeated key keeps its first position and takes the last value, as in Python
                }
                Ok(out)
            }
        }

        d.deserialize_any(V)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_key_order_and_writes_like_python() {
        // expected text: json.dumps(json.loads(src)) and json.dumps(..., ensure_ascii=False) in Python
        let src = r#"{"b":1,"a":[1.0,2.5,-3,true,null],"é":"x\"y\\z\n\t\u0001","n":{"k":"日本 😀"},"b":2}"#;
        let j = Json::parse(src).unwrap();
        assert_eq!(
            j.dumps(true),
            r#"{"b": 2, "a": [1.0, 2.5, -3, true, null], "\u00e9": "x\"y\\z\n\t\u0001", "n": {"k": "\u65e5\u672c \ud83d\ude00"}}"#
        );
        assert_eq!(j.dumps(false), r#"{"b": 2, "a": [1.0, 2.5, -3, true, null], "é": "x\"y\\z\n\t\u0001", "n": {"k": "日本 😀"}}"#);
    }

    #[test]
    fn python_semantics() {
        let j = Json::parse(r#"{"a": "", "b": 0, "c": "x", "d": null, "e": 2.0, "f": 2}"#).unwrap();
        assert_eq!(first_truthy(&[j.get("a"), j.get("b"), j.get("zz"), j.get("c")]), Some(&Json::from("x")));
        assert!(py_eq(j.get("d"), j.get("missing")));
        assert!(py_eq(j.get("e"), j.get("f")));
        assert!(!py_eq(j.get("b"), j.get("d")));
        assert_eq!(j.get("e").unwrap().py_str(), "2.0");
        assert_eq!(j.get("f").unwrap().py_str(), "2");
        assert_eq!(Json::Null.py_str(), "None");
        assert_eq!(Json::from(Some(1.5)).dumps(true), "1.5");
        assert_eq!(Json::from(None::<f64>).dumps(true), "null");
    }
}

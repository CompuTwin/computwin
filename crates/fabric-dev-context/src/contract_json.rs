//! Bounded JSON parsing that retains number lexemes and rejects duplicate keys.

use crate::contract::{ContractError, DecodeOptions, Stage};
use serde::{
    de::{self, MapAccess, SeqAccess, Visitor},
    Deserialize, Deserializer,
};
use serde_json::{Map, Number, Value};
use std::{collections::BTreeMap, fmt};

// Exact language of the frozen FileUri pattern. Generated string wrappers can
// see additive error fields while trying a success variant, so these strings
// are not necessarily constrained by that success field's schema. Scan them
// without retaining the regex engine's input-sized backtracking stack.
pub(crate) fn file_uri_matches(value: &str) -> bool {
    let Some(rest) = value.strip_prefix("file://") else {
        return false;
    };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let Some(path) = rest.strip_prefix('/') else {
        return false;
    };
    let mut bytes = path.as_bytes();
    while let Some(&byte) = bytes.first() {
        if byte == b'%' {
            if bytes.len() < 3 || !bytes[1].is_ascii_hexdigit() || !bytes[2].is_ascii_hexdigit() {
                return false;
            }
            bytes = &bytes[3..];
        } else if byte.is_ascii_alphanumeric() || b"._~!$&'()*+,;=:@/-".contains(&byte) {
            bytes = &bytes[1..];
        } else {
            return false;
        }
    }
    true
}

pub(crate) struct ParsedJson {
    pub value: Value,
    numbers: Box<[(usize, Box<str>)]>,
    paths: Box<[NumericPath]>,
}

// A segment is stored once per parsed edge, rather than repeating a complete
// JSON pointer for every numeric descendant of a long object key.
struct NumericPath {
    parent: usize,
    segment: NumericSegment,
}
enum NumericSegment {
    Field(Box<str>),
    Index(usize),
}
const ROOT_PATH: usize = usize::MAX;

impl ParsedJson {
    fn value_at(&self, path: usize) -> &Value {
        if path == ROOT_PATH {
            return &self.value;
        }
        let node = &self.paths[path];
        let parent = self.value_at(node.parent);
        match &node.segment {
            NumericSegment::Field(key) => parent.get(key.as_ref()),
            NumericSegment::Index(index) => parent.get(*index),
        }
        .expect("parser recorded a literal numeric location")
    }

    pub(crate) fn numeric_values(&self) -> impl Iterator<Item = (&Value, &str)> {
        self.numbers.iter().map(|(path, token)| {
            let value = self.value_at(*path);
            assert!(value.is_number(), "parser recorded a numeric location");
            (value, token.as_ref())
        })
    }
}

// Generated output extensions keep their public Value representation, but must
// not use Value::deserialize: optional Serde features interpret special map keys
// as internal number/raw-value transports. At the typed boundary, actual numbers
// have already been canonicalized, so every map here is literal object data.
pub(crate) fn deserialize_extensions<'de, D>(
    deserializer: D,
) -> Result<Map<String, Value>, D::Error>
where
    D: Deserializer<'de>,
{
    let fields = BTreeMap::<String, LiteralValue>::deserialize(deserializer)?;
    Ok(fields
        .into_iter()
        .map(|(key, value)| (key, value.0))
        .collect())
}

struct LiteralValue(Value);

impl<'de> Deserialize<'de> for LiteralValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct LiteralVisitor;

        impl<'de> Visitor<'de> for LiteralVisitor {
            type Value = Value;

            fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
                formatter.write_str("a literal JSON value")
            }

            fn visit_unit<E>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_none<E>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
                Ok(Value::Bool(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
                Ok(Value::Number(value.into()))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
                Ok(Value::Number(value.into()))
            }

            fn visit_i128<E: de::Error>(self, value: i128) -> Result<Value, E> {
                Number::from_i128(value)
                    .map(Value::Number)
                    .ok_or_else(|| E::custom("JSON integer is out of range"))
            }

            fn visit_u128<E: de::Error>(self, value: u128) -> Result<Value, E> {
                Number::from_u128(value)
                    .map(Value::Number)
                    .ok_or_else(|| E::custom("JSON integer is out of range"))
            }

            fn visit_f64<E: de::Error>(self, value: f64) -> Result<Value, E> {
                Number::from_f64(value)
                    .map(Value::Number)
                    .ok_or_else(|| E::custom("Non-finite JSON number"))
            }

            fn visit_str<E>(self, value: &str) -> Result<Value, E> {
                Ok(Value::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Value, E> {
                Ok(Value::String(value))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<Value, A::Error> {
                let mut values = Vec::new();
                while let Some(value) = sequence.next_element::<LiteralValue>()? {
                    values.push(value.0);
                }
                Ok(Value::Array(values))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
                let mut values = Map::new();
                while let Some((key, value)) = map.next_entry::<String, LiteralValue>()? {
                    values.insert(key, value.0);
                }
                Ok(Value::Object(values))
            }
        }

        deserializer.deserialize_any(LiteralVisitor).map(Self)
    }
}

fn invalid(message: impl Into<String>) -> ContractError {
    ContractError::new(Stage::Decode, message)
}

/// Bound already-parsed SDK values before calling Serde's recursive serializer.
pub(crate) fn encode(value: &Value, options: DecodeOptions<'_>) -> Result<String, ContractError> {
    if options.max_bytes == 0 || options.max_depth == 0 {
        return Err(ContractError::new(
            Stage::Context,
            "JSON limits must be positive",
        ));
    }
    fn check(
        value: &Value,
        depth: usize,
        remaining: &mut Option<usize>,
        maximum: usize,
    ) -> Result<(), ContractError> {
        if (value.is_array() || value.is_object()) && depth >= maximum {
            return Err(invalid("JSON nesting exceeds the configured depth limit"));
        }
        // This is a lower bound; the writer below also counts actual escaping.
        let minimum = match value {
            Value::Array(items) => 2usize.saturating_add(items.len().saturating_sub(1)),
            Value::Object(fields) => 2usize.saturating_add(fields.len().saturating_sub(1)),
            Value::String(text) => 2usize.saturating_add(text.len()),
            _ => 1,
        };
        if let Some(left) = remaining {
            *left = left
                .checked_sub(minimum)
                .ok_or_else(|| invalid("JSON payload exceeds the configured byte limit"))?;
        }
        match value {
            Value::Array(items) => {
                for item in items {
                    check(item, depth + 1, remaining, maximum)?;
                }
            }
            Value::Object(fields) => {
                for (key, item) in fields {
                    if let Some(left) = remaining {
                        *left = left
                            .checked_sub(key.len().saturating_add(3))
                            .ok_or_else(|| {
                                invalid("JSON payload exceeds the configured byte limit")
                            })?;
                    }
                    check(item, depth + 1, remaining, maximum)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut remaining = options.resource_policy.allowance(options.max_bytes);
    check(value, 0, &mut remaining, options.max_depth)?;
    struct Writer {
        bytes: Vec<u8>,
        maximum: Option<usize>,
    }
    impl std::io::Write for Writer {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if self
                .bytes
                .len()
                .checked_add(bytes.len())
                .is_none_or(|total| self.maximum.is_some_and(|maximum| total > maximum))
            {
                return Err(std::io::Error::other(
                    "JSON payload exceeds the configured byte limit",
                ));
            }
            self.bytes.extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = Writer {
        bytes: Vec::new(),
        maximum: options.resource_policy.allowance(options.max_bytes),
    };
    serde_json::to_writer(&mut writer, value).map_err(|error| invalid(error.to_string()))?;
    Ok(String::from_utf8(writer.bytes).expect("Serde serialized UTF-8 JSON"))
}

struct Parser<'a> {
    raw: &'a str,
    offset: usize,
    max_depth: usize,
    numbers: Vec<(usize, Box<str>)>,
    paths: Vec<NumericPath>,
}

impl Parser<'_> {
    fn peek(&self) -> Option<u8> {
        self.raw.as_bytes().get(self.offset).copied()
    }
    fn whitespace(&mut self) {
        while self
            .peek()
            .is_some_and(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        {
            self.offset += 1;
        }
    }
    fn take(&mut self, byte: u8) -> Result<(), ContractError> {
        self.whitespace();
        if self.peek() != Some(byte) {
            return Err(invalid("Malformed JSON delimiter"));
        }
        self.offset += 1;
        Ok(())
    }
    fn string(&mut self) -> Result<String, ContractError> {
        self.whitespace();
        let start = self.offset;
        self.take(b'"')?;
        let mut escaped = false;
        while let Some(byte) = self.peek() {
            self.offset += 1;
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                return serde_json::from_str(&self.raw[start..self.offset])
                    .map_err(|error| invalid(error.to_string()));
            }
        }
        Err(invalid("Unterminated JSON string"))
    }
    fn child_path(&mut self, parent: usize, segment: NumericSegment) -> usize {
        let id = self.paths.len();
        self.paths.push(NumericPath { parent, segment });
        id
    }
    fn value(&mut self, path: usize, depth: usize) -> Result<Value, ContractError> {
        self.whitespace();
        if matches!(self.peek(), Some(b'{' | b'[')) && depth >= self.max_depth {
            return Err(invalid("JSON nesting exceeds the configured depth limit"));
        }
        match self.peek() {
            Some(b'{') => {
                self.offset += 1;
                self.whitespace();
                let mut object = Map::new();
                if self.peek() == Some(b'}') {
                    self.offset += 1;
                    return Ok(Value::Object(object));
                }
                loop {
                    let key = self.string()?;
                    if object.contains_key(&key) {
                        return Err(invalid("Duplicate JSON object key"));
                    }
                    self.take(b':')?;
                    let child_path =
                        self.child_path(path, NumericSegment::Field(key.clone().into_boxed_str()));
                    let child = self.value(child_path, depth + 1)?;
                    object.insert(key, child);
                    self.whitespace();
                    if self.peek() == Some(b'}') {
                        self.offset += 1;
                        break;
                    }
                    self.take(b',')?;
                }
                Ok(Value::Object(object))
            }
            Some(b'[') => {
                self.offset += 1;
                self.whitespace();
                let mut array = Vec::new();
                if self.peek() == Some(b']') {
                    self.offset += 1;
                    return Ok(Value::Array(array));
                }
                loop {
                    let child_path = self.child_path(path, NumericSegment::Index(array.len()));
                    array.push(self.value(child_path, depth + 1)?);
                    self.whitespace();
                    if self.peek() == Some(b']') {
                        self.offset += 1;
                        break;
                    }
                    self.take(b',')?;
                }
                Ok(Value::Array(array))
            }
            Some(b'"') => self.string().map(Value::String),
            Some(b'n' | b't' | b'f') => {
                for (literal, value) in [
                    ("null", Value::Null),
                    ("true", Value::Bool(true)),
                    ("false", Value::Bool(false)),
                ] {
                    if self.raw[self.offset..].starts_with(literal) {
                        self.offset += literal.len();
                        return Ok(value);
                    }
                }
                Err(invalid("Invalid JSON literal"))
            }
            Some(b'-' | b'0'..=b'9') => {
                let start = self.offset;
                while self.peek().is_some_and(|byte| {
                    !matches!(byte, b' ' | b'\t' | b'\r' | b'\n' | b',' | b'}' | b']')
                }) {
                    self.offset += 1;
                }
                let token = &self.raw[start..self.offset];
                let number: Number =
                    serde_json::from_str(token).map_err(|error| invalid(error.to_string()))?;
                if !number.as_f64().is_some_and(f64::is_finite) {
                    return Err(invalid("Non-finite JSON number"));
                }
                self.numbers.push((path, token.into()));
                Ok(Value::Number(number))
            }
            _ => Err(invalid("Expected JSON value")),
        }
    }
}

pub(crate) fn parse(raw: &str, options: DecodeOptions<'_>) -> Result<ParsedJson, ContractError> {
    if options.max_bytes == 0 || options.max_depth == 0 {
        return Err(ContractError::new(
            Stage::Context,
            "JSON limits must be positive",
        ));
    }
    if options
        .resource_policy
        .allowance(options.max_bytes)
        .is_some_and(|limit| raw.len() > limit)
    {
        return Err(invalid("JSON payload exceeds the configured byte limit"));
    }
    let mut parser = Parser {
        raw,
        offset: 0,
        max_depth: options.max_depth,
        numbers: Vec::new(),
        paths: Vec::new(),
    };
    let value = parser.value(ROOT_PATH, 0)?;
    parser.whitespace();
    if parser.offset != raw.len() {
        return Err(invalid("Trailing content after JSON value"));
    }
    Ok(ParsedJson {
        value,
        numbers: parser.numbers.into_boxed_slice(),
        paths: parser.paths.into_boxed_slice(),
    })
}

// Called only after exact schema checks. Preserve integer representations and
// normalize ordinary floating output to binary64 even if another workspace
// dependency enables arbitrary_precision. Canonical Numbers deserialize as
// primitives, never synthetic maps that could be confused with literal objects.
pub(crate) fn canonicalize_integers(value: &mut Value) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(canonicalize_integers),
        Value::Object(fields) => fields.values_mut().for_each(canonicalize_integers),
        Value::Number(number) => {
            *number = if let Some(n) = number.as_u64() {
                Number::from(n)
            } else if let Some(n) = number.as_i64() {
                Number::from(n)
            } else {
                Number::from_f64(number.as_f64().expect("validated finite JSON number"))
                    .expect("validated finite JSON number")
            };
            if number.is_f64() {
                let n = number.as_f64().unwrap();
                if n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0 {
                    *number = Number::from(n as i64);
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_uri_scanner_preserves_frozen_pattern_and_generated_diagnostics() {
        let common: Value = serde_json::from_str(include_str!(
            "../../../contracts/development/v1/common.schema.json"
        ))
        .unwrap();
        let pattern = common["$defs"]["FileUri"]["pattern"].as_str().unwrap();
        let original = regress::Regex::new(pattern).unwrap();
        let rejection = format!("doesn't match pattern \"{pattern}\"");
        let check = |value: &str| {
            let expected = original.find(value).is_some();
            assert_eq!(file_uri_matches(value), expected, "URI {value:?}");
            match value.parse::<crate::generated::RtCommonFileUri>() {
                Ok(uri) => {
                    assert!(expected, "URI {value:?}");
                    assert_eq!(String::from(uri), value);
                }
                Err(error) => {
                    assert!(!expected, "URI {value:?}");
                    assert_eq!(error.to_string(), rejection);
                }
            }
        };
        for value in [
            "",
            "file://",
            "file:///",
            "file://localhost/",
            "file://localhost",
            "file://other/",
            "file://LOCALHOST/",
            "FILE:///",
            "file:////",
            "file:///.././",
            "file:///%00%ff%FF",
            "file:///%",
            "file:///%0",
            "file:///%GG",
            "file:///é",
            "file:///🦀",
            "file:///a\n",
            "file:///a\r\n",
        ] {
            check(value);
        }
        for first in 0..=127u8 {
            for second in 0..=127u8 {
                check(&format!(
                    "file:///{}{}",
                    char::from(first),
                    char::from(second)
                ));
                check(&format!(
                    "file://localhost/%{}{}",
                    char::from(first),
                    char::from(second)
                ));
            }
        }
        let long = format!("file:///{}", "a".repeat(16000));
        check(&long);
        check(&format!("{long}%"));
        check(&format!("{long}é"));
    }

    // Count actual segment/token backing and the exact boxed slice layouts.
    // Allocator bookkeeping, the Value tree and validator storage are separate.
    fn numeric_metadata_bytes(parsed: &ParsedJson) -> usize {
        parsed.paths.len() * std::mem::size_of::<NumericPath>()
            + parsed.numbers.len() * std::mem::size_of::<(usize, Box<str>)>()
            + parsed
                .paths
                .iter()
                .map(|path| match &path.segment {
                    NumericSegment::Field(key) => key.len(),
                    NumericSegment::Index(_) => 0,
                })
                .sum::<usize>()
            + parsed
                .numbers
                .iter()
                .map(|(_, token)| token.len())
                .sum::<usize>()
    }

    #[test]
    fn shared_numeric_prefix_metadata_stays_within_linear_byte_allowance() {
        let key = format!("prefix/~{}", "k".repeat(4096));
        let leaves = 2048;
        let raw = format!(
            "{{{}:[{}]}}",
            serde_json::to_string(&key).unwrap(),
            std::iter::repeat_n("1e0", leaves)
                .collect::<Vec<_>>()
                .join(",")
        );
        let parsed = parse(&raw, DecodeOptions::default()).expect("bounded shallow JSON");
        assert_eq!(parsed.value[&key].as_array().unwrap().len(), leaves);
        assert_eq!(parsed.numbers.len(), leaves);
        assert!(parsed.numeric_values().all(|(_, token)| token == "1e0"));
        let bytes = numeric_metadata_bytes(&parsed);
        eprintln!(
            "encoded_bytes={}; numeric_metadata_bytes={bytes}; allowance={}",
            raw.len(),
            64 * raw.len()
        );
        assert!(
            bytes <= 64 * raw.len(),
            "shared numeric prefix exceeds the linear byte allowance: {bytes} > {}",
            64 * raw.len()
        );
    }

    #[test]
    fn numeric_locations_preserve_literal_keys_and_exact_tokens_after_object_reordering() {
        use crate::contract_numbers::{with_tokens, ExactNumber};
        use jsonschema::Keyword;
        use serde_json::json;

        let parsed = parse(
            r#"{"z/key":[1.00000000000000001,1],"a~b":{"":9007199254740993.0},"0":1e0,"β/~":{"":2e1}}"#,
            DecodeOptions::default(),
        )
        .unwrap();
        let expected = [
            ("/z~1key/0", "1.00000000000000001"),
            ("/z~1key/1", "1"),
            ("/a~0b/", "9007199254740993.0"),
            ("/0", "1e0"),
            ("/β~1~0/", "2e1"),
        ];
        assert_eq!(parsed.numeric_values().count(), expected.len());
        for (pointer, token) in expected {
            let value = parsed.value.pointer(pointer).expect("literal JSON pointer");
            assert_eq!(
                parsed
                    .numeric_values()
                    .find_map(|(found, lexeme)| { std::ptr::eq(found, value).then_some(lexeme) }),
                Some(token),
                "wrong numeric token at {pointer}",
            );
        }
        let integer = ExactNumber::new(&json!({"integer":true}));
        with_tokens(&parsed, || {
            assert!(!integer.is_valid(parsed.value.pointer("/z~1key/0").unwrap()));
            for pointer in ["/z~1key/1", "/a~0b/", "/0", "/β~1~0/"] {
                assert!(integer.is_valid(parsed.value.pointer(pointer).unwrap()));
            }
        });
        let root = parse("-0.0", DecodeOptions::default()).unwrap();
        assert_eq!(root.numeric_values().next().unwrap().1, "-0.0");
        with_tokens(&root, || assert!(integer.is_valid(&root.value)));
    }
}

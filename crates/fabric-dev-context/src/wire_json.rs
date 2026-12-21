//! Original JSON object-field spans without changing Serde's global features.

use serde::de::IgnoredAny;
use std::{collections::BTreeMap, ops::Range};

/// Why raw text is not one JSON object with unique top-level keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectError {
    /// Not JSON.
    Syntax,
    /// JSON, but not an object, or an object with a duplicate key.
    Shape,
}

// IgnoredAny validates syntax without converting numbers to binary64. It also
// leaves duplicate nested keys for the domain decoder. Only the current object's
// keys are decoded here, so escaped duplicate envelope/parameter keys fail.
/// Byte spans of each top-level field value of the JSON object `raw`.
pub fn fields(raw: &str) -> Result<BTreeMap<String, Range<usize>>, ObjectError> {
    serde_json::from_str::<IgnoredAny>(raw).map_err(|_| ObjectError::Syntax)?;
    let bytes = raw.as_bytes();
    let whitespace = |offset: &mut usize| {
        while bytes
            .get(*offset)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        {
            *offset += 1;
        }
    };
    let mut offset = 0;
    whitespace(&mut offset);
    if bytes.get(offset) != Some(&b'{') {
        return Err(ObjectError::Shape);
    }
    offset += 1;
    let mut fields = BTreeMap::new();
    loop {
        whitespace(&mut offset);
        if bytes.get(offset) == Some(&b'}') {
            break;
        }
        let mut keys = serde_json::Deserializer::from_str(&raw[offset..]).into_iter::<String>();
        let key = keys
            .next()
            .ok_or(ObjectError::Syntax)?
            .map_err(|_| ObjectError::Syntax)?;
        offset += keys.byte_offset();
        whitespace(&mut offset);
        if bytes.get(offset) != Some(&b':') {
            return Err(ObjectError::Syntax);
        }
        offset += 1;
        whitespace(&mut offset);
        let start = offset;
        let mut values =
            serde_json::Deserializer::from_str(&raw[offset..]).into_iter::<IgnoredAny>();
        values
            .next()
            .ok_or(ObjectError::Syntax)?
            .map_err(|_| ObjectError::Syntax)?;
        offset += values.byte_offset();
        if fields.insert(key, start..offset).is_some() {
            return Err(ObjectError::Shape);
        }
        whitespace(&mut offset);
        match bytes.get(offset) {
            Some(b',') => offset += 1,
            Some(b'}') => break,
            _ => return Err(ObjectError::Syntax),
        }
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn spans_keep_exact_numbers_nested_duplicates_unicode_and_escaped_delimiters() {
        let raw = r#" { "a": 1.00000000000000000001, "b": 1e9999, "c":{"x":1,"x":2}, "é/~": ["\"}[]",true,null] } "#;
        let ranges = fields(raw).ok().unwrap();
        assert_eq!(&raw[ranges["a"].clone()], "1.00000000000000000001");
        assert_eq!(&raw[ranges["b"].clone()], "1e9999");
        assert_eq!(&raw[ranges["c"].clone()], r#"{"x":1,"x":2}"#);
        assert_eq!(&raw[ranges["é/~"].clone()], r#"["\"}[]",true,null]"#);
    }
    #[test]
    fn syntax_shape_and_duplicate_decoded_fields_are_rejected() {
        for raw in [
            "{",
            r#"{"x":01}"#,
            r#"{"x":true,}"#,
            r#"{"x":1} false"#,
            r#"{"x":1e}"#,
            r#"{"x":"\q"}"#,
        ] {
            assert!(matches!(fields(raw), Err(ObjectError::Syntax)), "{raw}");
        }
        for raw in ["[]", "null", r#"{"x":1,"\u0078":2}"#] {
            assert!(matches!(fields(raw), Err(ObjectError::Shape)), "{raw}");
        }
    }
}

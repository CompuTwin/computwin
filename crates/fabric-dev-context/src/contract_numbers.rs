//! Exact decimal rules layered onto the full JSON Schema validator. The pinned
//! validator is synchronous; scoped thread-local tokens let cached keywords
//! read the original number without sharing request state across threads.

use crate::contract_json::ParsedJson;
use jsonschema::{Keyword, ValidationError};
use num_bigint::{BigInt, Sign};
use serde_json::Value;
use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

#[derive(Clone)]
struct Decimal {
    sign: i8,
    digits: String,
    exponent: BigInt,
}
impl Decimal {
    fn parse(token: &str) -> Self {
        let negative = token.starts_with('-');
        let unsigned = token.strip_prefix('-').unwrap_or(token);
        let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
        let digits = mantissa.replace('.', "");
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() {
            return Self {
                sign: 0,
                digits: "0".to_owned(),
                exponent: BigInt::from(0),
            };
        }
        let fraction = mantissa
            .split_once('.')
            .map_or(0, |(_, fraction)| fraction.len());
        let coefficient = digits.trim_end_matches('0');
        let exponent = exponent.parse::<BigInt>().expect("strict numeric lexeme")
            - BigInt::from(fraction)
            + BigInt::from(digits.len() - coefficient.len());
        // BigInt arithmetic may leave heap capacity attached to a zero value.
        // Replace it instead of clearing it so scoped numeric tokens retain no
        // exponent limbs when normalization yields mathematical zero.
        let exponent = if exponent.sign() == Sign::NoSign {
            BigInt::from(0)
        } else {
            exponent
        };
        Self {
            sign: if negative { -1 } else { 1 },
            digits: coefficient.to_owned(),
            exponent,
        }
    }
    fn compare(&self, other: &Self) -> Ordering {
        if self.sign != other.sign {
            return self.sign.cmp(&other.sign);
        }
        if self.sign == 0 {
            return Ordering::Equal;
        }
        let magnitude = (BigInt::from(self.digits.len()) + &self.exponent)
            .cmp(&(BigInt::from(other.digits.len()) + &other.exponent));
        let order = if magnitude == Ordering::Equal {
            let len = self.digits.len().max(other.digits.len());
            self.digits
                .bytes()
                .chain(std::iter::repeat(b'0'))
                .take(len)
                .cmp(
                    other
                        .digits
                        .bytes()
                        .chain(std::iter::repeat(b'0'))
                        .take(len),
                )
        } else {
            magnitude
        };
        if self.sign < 0 {
            order.reverse()
        } else {
            order
        }
    }
    fn key_len(&self) -> Option<usize> {
        let bytes = usize::try_from(self.exponent.bits().div_ceil(8))
            .ok()?
            .max(1);
        5usize
            .checked_add(self.digits.len())?
            .checked_add(bytes.checked_mul(2)?)
    }
    fn write_key(&self, key: &mut Vec<u8>) {
        // Uniqueness needs a canonical private identity, not decimal display.
        // Byte conversion avoids BigInt's recursive radix-10 formatting scratch.
        let (sign, bytes) = self.exponent.to_bytes_le();
        key.push(b'n');
        key.push(match self.sign {
            -1 => b'-',
            0 => b'0',
            1 => b'+',
            _ => unreachable!(),
        });
        key.push(b':');
        key.extend_from_slice(self.digits.as_bytes());
        key.push(b':');
        key.push(match sign {
            Sign::Minus => b'-',
            Sign::NoSign => b'0',
            Sign::Plus => b'+',
        });
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for byte in bytes {
            key.push(HEX[usize::from(byte >> 4)]);
            key.push(HEX[usize::from(byte & 15)]);
        }
    }
    #[cfg(test)]
    fn key(&self) -> String {
        let mut key = Vec::with_capacity(self.key_len().expect("numeric key length"));
        self.write_key(&mut key);
        String::from_utf8(key).expect("ASCII numeric key")
    }
}

// Retain original lexemes, not a normalized Decimal for every number. Most
// additive output numbers never reach an exact numeric rule. Checked numbers
// are normalized only for the current keyword or uniqueness leaf.
type Tokens = Box<[(usize, Box<str>)]>;
thread_local! { static NUMBERS: RefCell<Tokens> = RefCell::new(Box::new([])); }

fn token_at(tokens: &[(usize, Box<str>)], value: &Value) -> Option<Decimal> {
    let address = value as *const Value as usize;
    tokens
        .binary_search_by_key(&address, |(key, _)| *key)
        .ok()
        .map(|index| Decimal::parse(&tokens[index].1))
}

pub(crate) fn with_tokens<T>(parsed: &ParsedJson, action: impl FnOnce() -> T) -> T {
    // Addresses identify borrowed nodes only; no pointer is dereferenced. The
    // value is immutable and alive for this entire synchronous validation call.
    let mut tokens: Vec<_> = parsed
        .numeric_values()
        .map(|(value, token)| (value as *const Value as usize, Box::<str>::from(token)))
        .collect();
    // The immutable completed Value makes these addresses stable for the scoped
    // call. Unstable sorting uses no auxiliary heap buffer; no pointer is read.
    tokens.sort_unstable_by_key(|(address, _)| *address);
    let tokens = tokens.into_boxed_slice();
    NUMBERS.with(|slot| {
        struct Restore<'a> {
            slot: &'a RefCell<Tokens>,
            previous: Option<Tokens>,
        }
        impl Drop for Restore<'_> {
            fn drop(&mut self) {
                self.slot.replace(self.previous.take().unwrap());
            }
        }
        let _restore = Restore {
            slot,
            previous: Some(slot.replace(tokens)),
        };
        action()
    })
}

pub(crate) struct ExactNumber {
    integer: bool,
    bounds: BTreeMap<String, Decimal>,
    enumeration: Option<Vec<Decimal>>,
}
impl ExactNumber {
    pub(crate) fn new(rules: &Value) -> Self {
        let bounds = [
            "minimum",
            "maximum",
            "exclusiveMinimum",
            "exclusiveMaximum",
            "constant",
        ]
        .into_iter()
        .filter_map(|name| {
            rules
                .get(name)
                .map(|value| (name.to_owned(), Decimal::parse(&value.to_string())))
        })
        .collect();
        let enumeration = rules.get("enumeration").map(|values| {
            values
                .as_array()
                .unwrap()
                .iter()
                .filter(|value| value.is_number())
                .map(|value| Decimal::parse(&value.to_string()))
                .collect()
        });
        Self {
            integer: rules["integer"] == true,
            bounds,
            enumeration,
        }
    }
    fn matches(&self, value: &Decimal) -> bool {
        if self.integer && value.sign != 0 && value.exponent < BigInt::from(0) {
            return false;
        }
        for (rule, bound) in &self.bounds {
            let order = value.compare(bound);
            if !match rule.as_str() {
                "minimum" => order != Ordering::Less,
                "maximum" => order != Ordering::Greater,
                "exclusiveMinimum" => order == Ordering::Greater,
                "exclusiveMaximum" => order == Ordering::Less,
                "constant" => order == Ordering::Equal,
                _ => unreachable!(),
            } {
                return false;
            }
        }
        self.enumeration.as_ref().is_none_or(|items| {
            items
                .iter()
                .any(|item| value.compare(item) == Ordering::Equal)
        })
    }
}
impl<'i> Keyword<'i> for ExactNumber {
    fn validate(&self, instance: &'i Value) -> Result<(), ValidationError<'i>> {
        if self.is_valid(instance) {
            Ok(())
        } else {
            Err(ValidationError::custom(
                "number violates its exact decimal constraint",
            ))
        }
    }
    fn is_valid(&self, instance: &'i Value) -> bool {
        !instance.is_number()
            || NUMBERS.with(|tokens| {
                token_at(&tokens.borrow(), instance).is_some_and(|value| self.matches(&value))
            })
    }
}

pub(crate) struct UniqueItems(pub bool);
fn quoted_len(text: &str) -> Option<usize> {
    text.bytes().try_fold(2usize, |len, byte| {
        len.checked_add(match byte {
            b'"' | b'\\' | b'\x08' | b'\t' | b'\n' | b'\x0c' | b'\r' => 2,
            0..=31 => 6,
            _ => 1,
        })
    })
}
fn exact_key_len(value: &Value, tokens: &[(usize, Box<str>)]) -> Option<usize> {
    match value {
        Value::Number(_) => token_at(tokens, value)?.key_len(),
        Value::String(text) => quoted_len(text),
        Value::Null => Some(4),
        Value::Bool(value) => Some(if *value { 4 } else { 5 }),
        Value::Array(items) => items.iter().try_fold(
            2usize.checked_add(items.len().saturating_sub(1))?,
            |len, item| len.checked_add(exact_key_len(item, tokens)?),
        ),
        Value::Object(fields) => fields.iter().try_fold(
            2usize.checked_add(fields.len().saturating_sub(1))?,
            |len, (key, item)| {
                len.checked_add(quoted_len(key)?)?
                    .checked_add(1)?
                    .checked_add(exact_key_len(item, tokens)?)
            },
        ),
    }
}
fn write_exact_key(value: &Value, tokens: &[(usize, Box<str>)], out: &mut Vec<u8>) -> Option<()> {
    match value {
        Value::Number(_) => token_at(tokens, value)?.write_key(out),
        Value::Array(items) => {
            out.push(b'[');
            for (index, item) in items.iter().enumerate() {
                if index != 0 {
                    out.push(b',');
                }
                write_exact_key(item, tokens, out)?;
            }
            out.push(b']');
        }
        Value::Object(fields) => {
            // Keep canonical ordering even if serde_json's map feature changes.
            // Unstable sorting needs no auxiliary allocation.
            let mut ordered = Vec::with_capacity(fields.len());
            ordered.extend(fields.iter());
            ordered.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
            out.push(b'{');
            for (index, (key, item)) in ordered.into_iter().enumerate() {
                if index != 0 {
                    out.push(b',');
                }
                serde_json::to_writer(&mut *out, key).ok()?;
                out.push(b':');
                write_exact_key(item, tokens, out)?;
            }
            out.push(b'}');
        }
        _ => serde_json::to_writer(&mut *out, value).ok()?,
    }
    Some(())
}
fn exact_key(value: &Value, tokens: &[(usize, Box<str>)]) -> Option<String> {
    let len = exact_key_len(value, tokens)?;
    let mut out = Vec::with_capacity(len);
    write_exact_key(value, tokens, &mut out)?;
    debug_assert_eq!(out.len(), len);
    String::from_utf8(out).ok()
}
impl<'i> Keyword<'i> for UniqueItems {
    fn validate(&self, instance: &'i Value) -> Result<(), ValidationError<'i>> {
        if self.is_valid(instance) {
            Ok(())
        } else {
            Err(ValidationError::custom("array repeats a JSON value"))
        }
    }
    fn is_valid(&self, instance: &'i Value) -> bool {
        let Some(items) = instance.as_array().filter(|_| self.0) else {
            return true;
        };
        NUMBERS.with(|tokens| {
            let tokens = tokens.borrow();
            let keys = items
                .iter()
                .map(|item| exact_key(item, &tokens))
                .collect::<Option<BTreeSet<_>>>();
            keys.is_some_and(|keys| keys.len() == items.len())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{exact_key, Decimal};
    use serde_json::Value;

    #[test]
    fn numeric_scopes_preserve_lexemes_and_restore_after_unwind() {
        use super::{with_tokens, ExactNumber, UniqueItems, NUMBERS};
        use crate::{contract::DecodeOptions, contract_json};
        use jsonschema::Keyword;
        use std::panic::{catch_unwind, AssertUnwindSafe};

        let outer =
            contract_json::parse("[1,1.00000000000000001]", DecodeOptions::default()).unwrap();
        let inner = contract_json::parse("[1.0,10e-1]", DecodeOptions::default()).unwrap();
        let one = ExactNumber::new(&serde_json::json!({"constant": 1}));
        with_tokens(&outer, || {
            assert!(one.is_valid(&outer.value[0]));
            assert!(!one.is_valid(&outer.value[1]));
            assert!(UniqueItems(true).is_valid(&outer.value));
            let before = NUMBERS.with(|tokens| exact_key(&outer.value, &tokens.borrow()).unwrap());
            let result = catch_unwind(AssertUnwindSafe(|| {
                with_tokens(&inner, || {
                    assert!(one.is_valid(&inner.value[0]));
                    assert!(one.is_valid(&inner.value[1]));
                    assert!(!UniqueItems(true).is_valid(&inner.value));
                    // A pointer from the suspended scope must not resolve in
                    // the current table, even when its rounded value matches.
                    assert!(!one.is_valid(&outer.value[0]));
                    panic!("exercise numeric scope restoration");
                });
            }));
            let panic = result.expect_err("inner scope must exercise unwinding");
            assert_eq!(
                panic.downcast_ref::<&str>(),
                Some(&"exercise numeric scope restoration"),
                "unexpected assertion panic in numeric scope"
            );
            assert!(one.is_valid(&outer.value[0]));
            assert!(!one.is_valid(&outer.value[1]));
            let after = NUMBERS.with(|tokens| exact_key(&outer.value, &tokens.borrow()).unwrap());
            assert_eq!(before, after);
        });
        NUMBERS.with(|tokens| assert!(tokens.borrow().is_empty()));
    }

    #[test]
    fn structural_key_capacity() {
        let value = Value::Array(vec![Value::String("x".repeat(4096))]);
        let key = exact_key(&value, &[]).unwrap();
        assert_eq!(
            key.capacity(),
            key.len(),
            "structural key retains spare output capacity"
        );
    }

    #[test]
    fn structural_keys_preserve_json_identity() {
        let key = |value: Value| exact_key(&value, &[]).unwrap();
        assert_eq!(
            key(serde_json::json!({"a/b~c": [true, null, "\u{0}\n\"\\é"], "z": {}})),
            key(serde_json::json!({"z": {}, "a/b~c": [true, null, "\u{0}\n\"\\é"]}))
        );
        for (left, right) in [
            (serde_json::json!(["a", "b"]), serde_json::json!(["a,b"])),
            (serde_json::json!(true), serde_json::json!("true")),
            (serde_json::json!([]), serde_json::json!({})),
            (serde_json::json!([[null]]), serde_json::json!([null])),
            (
                serde_json::json!({"a:b": "c"}),
                serde_json::json!({"a": "b:c"}),
            ),
        ] {
            assert_ne!(key(left), key(right));
        }
        assert!(exact_key(&serde_json::json!([1]), &[]).is_none());
    }

    #[test]
    fn structural_keys_match_json_escaping_without_numeric_tokens() {
        let text: String = (0..=127).map(char::from).chain("é𝄞".chars()).collect();
        for value in [
            Value::String(text.clone()),
            serde_json::json!({text: [false, null, "quoted\"\\", {}]}),
        ] {
            let expected = value.to_string();
            let key = exact_key(&value, &[]).unwrap();
            assert_eq!(key, expected);
            assert_eq!(key.capacity(), key.len());
        }
    }

    #[test]
    fn numeric_key_capacity() {
        let decimal = Decimal::parse(&format!("1e-{}", "9".repeat(4096)));
        let magnitude_bytes = usize::try_from(decimal.exponent.bits().div_ceil(8))
            .unwrap()
            .max(1);
        let bound = 5 + decimal.digits.len() + 2 * magnitude_bytes;
        let key = decimal.key();
        assert!(
            key.capacity() <= bound,
            "numeric key capacity {} exceeds {bound}",
            key.capacity()
        );
    }

    #[test]
    fn numeric_keys_preserve_exact_normalization() {
        let key = |token: &str| Decimal::parse(token).key();
        for equivalent in ["100", "1000e-1", "0.1e3"] {
            assert_eq!(key("1e2"), key(equivalent));
        }
        for equivalent in ["1e0", "1e+0", "1e-0", "1.0", "10e-1", "0.01e2"] {
            assert_eq!(key("1"), key(equivalent));
            assert_eq!(
                Decimal::parse(equivalent).exponent.sign(),
                num_bigint::Sign::NoSign
            );
        }
        assert_eq!(key("-0"), key("0e999999"));
        assert_ne!(key("1"), key("-1"));
        assert_ne!(key("1"), key("1.00000000000000001"));
        let nines = "9".repeat(4096);
        let next = format!("1{}", "0".repeat(4096));
        assert_eq!(key(&format!("1e-{nines}")), key(&format!("10e-{next}")));
        assert_ne!(key(&format!("1e-{nines}")), key(&format!("1e-{next}")));
    }
}

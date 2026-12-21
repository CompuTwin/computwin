//! The one canonical JSON writer for persisted identities and documents.
//!
//! Rules (RT-ARCH-775):
//!
//! - object members are sorted by the UTF-8 bytes of their keys, at every
//!   depth; map keys convert to strings exactly as `serde_json::Value` maps
//!   convert them, so integer keys sort as strings (`"10"` before `"9"`);
//! - output is compact: no whitespace;
//! - strings use `serde_json` escaping and numbers use `serde_json` spelling;
//! - a repeated object key and a non-finite number are errors, never `null`
//!   or a last-value-wins merge.
//!
//! For finite inputs without repeated keys the bytes equal
//! `serde_json::to_vec(&serde_json::to_value(x)?)` (this crate's
//! `serde_json` has no `preserve_order`, so `Value` objects are sorted).
//! Persisted documents such as RT-ARCH-260's `system-model.json` were defined
//! through that whole-document `Value`; this writer produces the same bytes
//! without building the tree. Each object is buffered as (key, bytes) members
//! and sorted in place, while arrays stream their elements. Bool, integer,
//! `f64` and string leaves are written directly by `serde_json`; `f32`,
//! 128-bit integers, `char` and bytes still go through `to_value`, so their
//! spelling is the `Value` path's. [`ObjectWriter`] streams one object whose
//! caller supplies strictly ascending keys.
use std::io::Write;

use serde::ser::{self, Serialize};
use serde_json::{Error, Value};

/// Serialize `value` canonically; see the module rules.
pub fn to_vec<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, Error> {
    value.serialize(Canonical)
}

/// [`to_vec`] written to `writer`.
pub fn to_writer<W: Write, T: Serialize + ?Sized>(mut writer: W, value: &T) -> Result<(), Error> {
    writer.write_all(&to_vec(value)?).map_err(Error::io)
}

/// One canonical JSON object written member by member. Keys must arrive in
/// strictly ascending UTF-8 byte order; a repeated or out-of-order key is an
/// error. Each value is written with [`to_vec`].
pub struct ObjectWriter<W: Write> {
    writer: W,
    last_key: Option<String>,
}

impl<W: Write> ObjectWriter<W> {
    /// Open the object by writing `{`.
    pub fn new(mut writer: W) -> Result<Self, Error> {
        writer.write_all(b"{").map_err(Error::io)?;
        Ok(Self {
            writer,
            last_key: None,
        })
    }

    /// Write one member whose key sorts strictly after the previous one.
    pub fn member<T: Serialize + ?Sized>(&mut self, key: &str, value: &T) -> Result<(), Error> {
        let bytes = to_vec(value)?;
        self.key(key)?;
        self.writer.write_all(&bytes).map_err(Error::io)
    }

    /// Write one array-valued member element by element, so only one
    /// element is buffered at a time. The bytes equal [`Self::member`] with
    /// the same elements collected into a sequence.
    pub fn member_seq<'a, T: Serialize + 'a>(
        &mut self,
        key: &str,
        items: impl IntoIterator<Item = &'a T>,
    ) -> Result<(), Error> {
        self.key(key)?;
        self.writer.write_all(b"[").map_err(Error::io)?;
        for (index, item) in items.into_iter().enumerate() {
            let bytes = to_vec(item)?;
            if index > 0 {
                self.writer.write_all(b",").map_err(Error::io)?;
            }
            self.writer.write_all(&bytes).map_err(Error::io)?;
        }
        self.writer.write_all(b"]").map_err(Error::io)
    }

    fn key(&mut self, key: &str) -> Result<(), Error> {
        if let Some(last) = &self.last_key {
            if key.as_bytes() <= last.as_bytes() {
                return Err(ser::Error::custom(format!(
                    "canonical JSON object key {key:?} does not sort after {last:?}"
                )));
            }
            self.writer.write_all(b",").map_err(Error::io)?;
        }
        serde_json::to_writer(&mut self.writer, key)?;
        self.writer.write_all(b":").map_err(Error::io)?;
        self.last_key = Some(key.to_owned());
        Ok(())
    }

    /// Close the object and return the writer.
    pub fn finish(mut self) -> Result<W, Error> {
        self.writer.write_all(b"}").map_err(Error::io)?;
        Ok(self.writer)
    }
}

fn finite(value: f64) -> Result<(), Error> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(ser::Error::custom(format!(
            "non-finite number {value} has no canonical JSON spelling"
        )))
    }
}

fn leaf<T: Serialize + ?Sized>(value: &T) -> Result<Vec<u8>, Error> {
    serde_json::to_vec(&serde_json::to_value(value)?)
}

/// The `Value` serializer's map-key conversion, applied through `serde_json`.
fn key_string<K: Serialize + ?Sized>(key: &K) -> Result<String, Error> {
    struct OneKey<'a, K: ?Sized>(&'a K);
    impl<K: Serialize + ?Sized> Serialize for OneKey<'_, K> {
        fn serialize<S: ser::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            use ser::SerializeMap;
            let mut map = serializer.serialize_map(Some(1))?;
            map.serialize_entry(self.0, &())?;
            map.end()
        }
    }
    match serde_json::to_value(OneKey(key))? {
        Value::Object(map) if map.len() == 1 => Ok(map.into_iter().next().unwrap().0),
        _ => Err(ser::Error::custom(
            "canonical JSON map key did not convert to one string",
        )),
    }
}

fn write_object(mut entries: Vec<(String, Vec<u8>)>) -> Result<Vec<u8>, Error> {
    // `String` orders by UTF-8 bytes, which is `Value`'s `BTreeMap` order.
    entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    if let Some(pair) = entries.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        return Err(ser::Error::custom(format!(
            "canonical JSON object repeats key {:?}",
            pair[0].0
        )));
    }
    let mut out = Vec::with_capacity(
        2 + entries
            .iter()
            .map(|(k, v)| k.len() + v.len() + 4)
            .sum::<usize>(),
    );
    out.push(b'{');
    for (index, (key, bytes)) in entries.into_iter().enumerate() {
        if index > 0 {
            out.push(b',');
        }
        serde_json::to_writer(&mut out, &key)?;
        out.push(b':');
        out.extend_from_slice(&bytes);
    }
    out.push(b'}');
    Ok(out)
}

fn wrap_variant(variant: &str, bytes: Vec<u8>) -> Result<Vec<u8>, Error> {
    write_object(vec![(variant.to_owned(), bytes)])
}

struct Canonical;

struct Seq {
    out: Vec<u8>,
    first: bool,
    variant: Option<&'static str>,
}

impl Seq {
    fn new(variant: Option<&'static str>) -> Self {
        Self {
            out: vec![b'['],
            first: true,
            variant,
        }
    }
    fn push<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        if !self.first {
            self.out.push(b',');
        }
        self.first = false;
        let bytes = value.serialize(Canonical)?;
        self.out.extend_from_slice(&bytes);
        Ok(())
    }
    fn finish(mut self) -> Result<Vec<u8>, Error> {
        self.out.push(b']');
        match self.variant {
            Some(variant) => wrap_variant(variant, self.out),
            None => Ok(self.out),
        }
    }
}

struct Object {
    entries: Vec<(String, Vec<u8>)>,
    pending_key: Option<String>,
    variant: Option<&'static str>,
}

impl Object {
    fn new(variant: Option<&'static str>) -> Self {
        Self {
            entries: Vec::new(),
            pending_key: None,
            variant,
        }
    }
    fn finish(self) -> Result<Vec<u8>, Error> {
        let object = write_object(self.entries)?;
        match self.variant {
            Some(variant) => wrap_variant(variant, object),
            None => Ok(object),
        }
    }
}

impl ser::Serializer for Canonical {
    type Ok = Vec<u8>;
    type Error = Error;
    type SerializeSeq = Seq;
    type SerializeTuple = Seq;
    type SerializeTupleStruct = Seq;
    type SerializeTupleVariant = Seq;
    type SerializeMap = Object;
    type SerializeStruct = Object;
    type SerializeStructVariant = Object;

    fn serialize_bool(self, v: bool) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_i8(self, v: i8) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_i16(self, v: i16) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_i32(self, v: i32) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_i64(self, v: i64) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_i128(self, v: i128) -> Result<Vec<u8>, Error> {
        leaf(&v)
    }
    fn serialize_u8(self, v: u8) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_u16(self, v: u16) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_u32(self, v: u32) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_u64(self, v: u64) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(&v)
    }
    fn serialize_u128(self, v: u128) -> Result<Vec<u8>, Error> {
        leaf(&v)
    }
    fn serialize_f32(self, v: f32) -> Result<Vec<u8>, Error> {
        finite(f64::from(v))?;
        leaf(&v)
    }
    fn serialize_f64(self, v: f64) -> Result<Vec<u8>, Error> {
        finite(v)?;
        serde_json::to_vec(&v)
    }
    fn serialize_char(self, v: char) -> Result<Vec<u8>, Error> {
        leaf(&v)
    }
    fn serialize_str(self, v: &str) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(v)
    }
    fn serialize_bytes(self, v: &[u8]) -> Result<Vec<u8>, Error> {
        leaf(v)
    }
    fn serialize_none(self) -> Result<Vec<u8>, Error> {
        Ok(b"null".to_vec())
    }
    fn serialize_some<T: Serialize + ?Sized>(self, value: &T) -> Result<Vec<u8>, Error> {
        value.serialize(self)
    }
    fn serialize_unit(self) -> Result<Vec<u8>, Error> {
        Ok(b"null".to_vec())
    }
    fn serialize_unit_struct(self, _name: &'static str) -> Result<Vec<u8>, Error> {
        Ok(b"null".to_vec())
    }
    fn serialize_unit_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
    ) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(variant)
    }
    fn serialize_newtype_struct<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        value: &T,
    ) -> Result<Vec<u8>, Error> {
        value.serialize(self)
    }
    fn serialize_newtype_variant<T: Serialize + ?Sized>(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        value: &T,
    ) -> Result<Vec<u8>, Error> {
        wrap_variant(variant, value.serialize(Canonical)?)
    }
    fn serialize_seq(self, _len: Option<usize>) -> Result<Seq, Error> {
        Ok(Seq::new(None))
    }
    fn serialize_tuple(self, _len: usize) -> Result<Seq, Error> {
        Ok(Seq::new(None))
    }
    fn serialize_tuple_struct(self, _name: &'static str, _len: usize) -> Result<Seq, Error> {
        Ok(Seq::new(None))
    }
    fn serialize_tuple_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Seq, Error> {
        Ok(Seq::new(Some(variant)))
    }
    fn serialize_map(self, _len: Option<usize>) -> Result<Object, Error> {
        Ok(Object::new(None))
    }
    fn serialize_struct(self, _name: &'static str, _len: usize) -> Result<Object, Error> {
        Ok(Object::new(None))
    }
    fn serialize_struct_variant(
        self,
        _name: &'static str,
        _index: u32,
        variant: &'static str,
        _len: usize,
    ) -> Result<Object, Error> {
        Ok(Object::new(Some(variant)))
    }
}

impl ser::SerializeSeq for Seq {
    type Ok = Vec<u8>;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.push(value)
    }
    fn end(self) -> Result<Vec<u8>, Error> {
        self.finish()
    }
}
impl ser::SerializeTuple for Seq {
    type Ok = Vec<u8>;
    type Error = Error;
    fn serialize_element<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.push(value)
    }
    fn end(self) -> Result<Vec<u8>, Error> {
        self.finish()
    }
}
impl ser::SerializeTupleStruct for Seq {
    type Ok = Vec<u8>;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.push(value)
    }
    fn end(self) -> Result<Vec<u8>, Error> {
        self.finish()
    }
}
impl ser::SerializeTupleVariant for Seq {
    type Ok = Vec<u8>;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        self.push(value)
    }
    fn end(self) -> Result<Vec<u8>, Error> {
        self.finish()
    }
}
impl ser::SerializeMap for Object {
    type Ok = Vec<u8>;
    type Error = Error;
    fn serialize_key<T: Serialize + ?Sized>(&mut self, key: &T) -> Result<(), Error> {
        self.pending_key = Some(key_string(key)?);
        Ok(())
    }
    fn serialize_value<T: Serialize + ?Sized>(&mut self, value: &T) -> Result<(), Error> {
        let key = self
            .pending_key
            .take()
            .ok_or_else(|| <Error as ser::Error>::custom("map value without a key"))?;
        self.entries.push((key, value.serialize(Canonical)?));
        Ok(())
    }
    fn end(self) -> Result<Vec<u8>, Error> {
        self.finish()
    }
}
impl ser::SerializeStruct for Object {
    type Ok = Vec<u8>;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.entries
            .push((key.to_owned(), value.serialize(Canonical)?));
        Ok(())
    }
    fn end(self) -> Result<Vec<u8>, Error> {
        self.finish()
    }
}
impl ser::SerializeStructVariant for Object {
    type Ok = Vec<u8>;
    type Error = Error;
    fn serialize_field<T: Serialize + ?Sized>(
        &mut self,
        key: &'static str,
        value: &T,
    ) -> Result<(), Error> {
        self.entries
            .push((key.to_owned(), value.serialize(Canonical)?));
        Ok(())
    }
    fn end(self) -> Result<Vec<u8>, Error> {
        self.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Serialize;
    use std::collections::{BTreeMap, HashMap};

    fn via_value<T: Serialize>(value: &T) -> Vec<u8> {
        serde_json::to_vec(&serde_json::to_value(value).unwrap()).unwrap()
    }

    #[derive(Serialize)]
    enum Shape {
        Unit,
        Newtype(u32),
        Tuple(i8, String),
        Struct { zeta: f32, alpha: Option<u8> },
    }

    #[derive(Serialize)]
    struct Inner {
        z: Vec<u8>,
        a: (),
        m: HashMap<u32, &'static str>,
    }

    #[derive(Serialize)]
    struct Outer {
        zulu: f32,
        alpha: f64,
        #[serde(flatten)]
        inner: Inner,
        shapes: Vec<Shape>,
        bytes: serde_bytes_like::Bytes,
        nested: BTreeMap<String, Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        skipped: Option<u8>,
        big: u128,
        neg: i64,
        text: &'static str,
        ch: char,
        bools: HashMap<bool, u8>,
    }

    mod serde_bytes_like {
        pub struct Bytes(pub Vec<u8>);
        impl serde::Serialize for Bytes {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_bytes(&self.0)
            }
        }
    }

    #[test]
    fn matches_the_value_path_for_every_serde_shape() {
        let value = Outer {
            zulu: 0.1,
            alpha: -1.25e-9,
            inner: Inner {
                z: vec![3, 1, 2],
                a: (),
                m: (0..40)
                    .map(|i| (i * 7919 % 101, "x\"\u{1}\u{2028}é"))
                    .collect(),
            },
            shapes: vec![
                Shape::Unit,
                Shape::Newtype(7),
                Shape::Tuple(-3, "t".into()),
                Shape::Struct {
                    zeta: 1e-7,
                    alpha: None,
                },
            ],
            bytes: serde_bytes_like::Bytes(vec![0, 255]),
            nested: [
                (
                    "b".to_string(),
                    serde_json::json!({"y":[1.5,{"k":null}],"x":"é"}),
                ),
                ("a".to_string(), serde_json::json!(-0.0)),
            ]
            .into_iter()
            .collect(),
            skipped: None,
            big: u64::MAX as u128,
            neg: i64::MIN,
            text: "line\nbreak",
            ch: '\u{10ffff}',
            bools: [(true, 1), (false, 0)].into_iter().collect(),
        };
        assert_eq!(to_vec(&value).unwrap(), via_value(&value));
    }

    /// RT-ARCH-775: the `Value` path keeps the last of a repeated key; the
    /// canonical writer refuses it instead of choosing a value.
    #[test]
    fn repeated_keys_are_refused_where_value_maps_keep_the_last() {
        struct Repeated;
        impl Serialize for Repeated {
            fn serialize<S: ser::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use ser::SerializeMap;
                let mut map = s.serialize_map(None)?;
                map.serialize_entry("k", &1)?;
                map.serialize_entry("a", &2)?;
                map.serialize_entry("k", &3)?;
                map.end()
            }
        }
        assert_eq!(via_value(&Repeated), br#"{"a":2,"k":3}"#);
        let error = to_vec(&Repeated).expect_err("a repeated key must be refused");
        assert!(error.to_string().contains("\"k\""), "{error}");
    }

    /// RT-ARCH-775: a non-finite float has no JSON spelling; it is refused
    /// wherever it appears instead of being written as `null`.
    #[test]
    fn rejects_non_finite_floats_anywhere() {
        #[derive(Serialize)]
        struct Field {
            x: f64,
        }
        #[derive(Serialize)]
        enum Payload {
            Value(f64),
        }
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let results = [
                to_vec(&bad),
                to_vec(&vec![1.0, bad]),
                to_vec(&BTreeMap::from([("k", bad)])),
                to_vec(&Some(bad)),
                to_vec(&Field { x: bad }),
                to_vec(&Payload::Value(bad)),
            ];
            for (position, result) in results.into_iter().enumerate() {
                let error = result.expect_err(&format!("{bad} at position {position}"));
                assert!(error.to_string().contains("non-finite"), "{error}");
            }
        }
    }

    /// RT-ARCH-775: a repeated object key is ambiguous; it is refused rather
    /// than resolved by keeping the last value.
    #[test]
    fn rejects_repeated_object_keys() {
        struct Repeated;
        impl Serialize for Repeated {
            fn serialize<S: ser::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                use ser::SerializeMap;
                let mut map = s.serialize_map(None)?;
                map.serialize_entry("a", &1)?;
                map.serialize_entry("b", &2)?;
                map.serialize_entry("a", &3)?;
                map.end()
            }
        }
        let error = to_vec(&Repeated).expect_err("a repeated key must be refused");
        assert!(error.to_string().contains("\"a\""), "{error}");
    }

    /// RT-ARCH-775: [`ObjectWriter`] streams members whose keys ascend.
    #[test]
    fn object_writer_requires_strictly_ascending_keys() {
        let mut object = ObjectWriter::new(Vec::new()).unwrap();
        object.member("a", &1).unwrap();
        object.member("b", &[true]).unwrap();
        assert!(object.member("b", &2).is_err(), "a repeated key");
        assert!(object.member("a", &3).is_err(), "a key that sorts earlier");
        object.member_seq("c", &[1.5, -0.0]).unwrap();
        assert!(
            object.member_seq("c", &[1]).is_err(),
            "a repeated sequence key"
        );
        assert_eq!(
            object.finish().unwrap(),
            br#"{"a":1,"b":[true],"c":[1.5,-0.0]}"#
        );
    }

    #[test]
    fn float_spelling_is_pinned() {
        for (value, spelling) in [
            (0.0, "0.0"),
            (-0.0, "-0.0"),
            (1.0, "1.0"),
            (0.1, "0.1"),
            (1e15, "1000000000000000.0"),
            (1e16, "1e+16"),
            (f64::MAX, "1.7976931348623157e+308"),
            (1e-5, "0.00001"),
            (1e-6, "1e-6"),
            (1e-7, "1e-7"),
            (5e-324, "5e-324"),
            (f64::MIN_POSITIVE, "2.2250738585072014e-308"),
        ] {
            assert_eq!(
                String::from_utf8(to_vec(&value).unwrap()).unwrap(),
                spelling,
                "{value:e}"
            );
        }
    }

    #[test]
    fn strings_escape_like_serde_json() {
        let text = "quote\" backslash\\ nl\n tab\t ctl\u{1} del\u{7f} sep\u{2028} é 🚀";
        assert_eq!(to_vec(text).unwrap(), serde_json::to_vec(text).unwrap());
        assert_eq!(
            to_vec(text).unwrap(),
            "\"quote\\\" backslash\\\\ nl\\n tab\\t ctl\\u0001 del\u{7f} sep\u{2028} é 🚀\""
                .as_bytes()
        );
    }

    #[test]
    fn keys_sort_by_utf8_bytes() {
        // UTF-16 code-unit order would put U+1F680 (a surrogate pair,
        // 0xD83D...) before U+FF61; UTF-8 byte order puts it after.
        let map: HashMap<&str, u8> = [("\u{1F680}", 4), ("\u{FF61}", 3), ("a", 2), ("B", 1)]
            .into_iter()
            .collect();
        assert_eq!(
            to_vec(&map).unwrap(),
            "{\"B\":1,\"a\":2,\"\u{FF61}\":3,\"\u{1F680}\":4}".as_bytes()
        );
    }

    #[test]
    fn integer_map_keys_sort_as_strings() {
        let map: BTreeMap<u32, u8> = [(9, 1), (10, 2)].into_iter().collect();
        assert_eq!(to_vec(&map).unwrap(), br#"{"10":2,"9":1}"#);
    }

    #[test]
    fn value_maps_are_sorted() {
        let value = serde_json::json!({"z": 1, "a": {"y": 2, "b": 3}});
        assert_eq!(
            serde_json::to_vec(&value).unwrap(),
            br#"{"a":{"b":3,"y":2},"z":1}"#
        );
        assert_eq!(to_vec(&value).unwrap(), serde_json::to_vec(&value).unwrap());
    }

    mod parity {
        use super::*;
        use proptest::prelude::*;
        use proptest::test_runner::{Config, RngSeed};

        fn finite_f64() -> impl Strategy<Value = f64> {
            prop_oneof![
                any::<f64>().prop_filter("finite", |value| value.is_finite()),
                Just(0.1),
                Just(-0.0),
                Just(1e16),
                Just(5e-324),
            ]
        }

        fn finite_f32() -> impl Strategy<Value = f32> {
            prop_oneof![
                any::<f32>().prop_filter("finite", |value| value.is_finite()),
                Just(0.1f32),
            ]
        }

        fn json_value() -> impl Strategy<Value = Value> {
            let leaf = prop_oneof![
                Just(Value::Null),
                any::<bool>().prop_map(Value::from),
                any::<i64>().prop_map(Value::from),
                any::<u64>().prop_map(Value::from),
                finite_f64().prop_map(Value::from),
                ".{0,6}".prop_map(Value::from),
            ];
            leaf.prop_recursive(4, 48, 6, |inner| {
                prop_oneof![
                    prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
                    prop::collection::btree_map(".{0,4}", inner, 0..6)
                        .prop_map(|map| Value::Object(map.into_iter().collect())),
                ]
            })
        }

        #[derive(Clone, Debug, Serialize)]
        enum Kind {
            Unit,
            Newtype(f32),
            Tuple(i16, String),
            Struct { zeta: f64, alpha: Option<u8> },
        }

        #[derive(Debug, Serialize)]
        struct Typed {
            zulu: f32,
            alpha: f64,
            kinds: Vec<Kind>,
            counts: HashMap<u32, i64>,
            named: BTreeMap<String, Option<f64>>,
            maybe: Option<String>,
            big: u128,
            ch: char,
        }

        fn kind() -> impl Strategy<Value = Kind> {
            prop_oneof![
                Just(Kind::Unit),
                finite_f32().prop_map(Kind::Newtype),
                (any::<i16>(), ".{0,4}").prop_map(|(n, s)| Kind::Tuple(n, s)),
                (finite_f64(), any::<Option<u8>>())
                    .prop_map(|(zeta, alpha)| Kind::Struct { zeta, alpha }),
            ]
        }

        fn typed() -> impl Strategy<Value = Typed> {
            (
                finite_f32(),
                finite_f64(),
                prop::collection::vec(kind(), 0..4),
                prop::collection::hash_map(any::<u32>(), any::<i64>(), 0..6),
                prop::collection::btree_map(".{0,4}", prop::option::of(finite_f64()), 0..4),
                prop::option::of(".{0,4}"),
                (any::<u64>(), any::<char>()),
            )
                .prop_map(|(zulu, alpha, kinds, counts, named, maybe, (big, ch))| {
                    Typed {
                        zulu,
                        alpha,
                        kinds,
                        counts,
                        named,
                        maybe,
                        big: u128::from(big),
                        ch,
                    }
                })
        }

        fn config() -> Config {
            Config {
                cases: 256,
                rng_seed: RngSeed::Fixed(0x775),
                failure_persistence: None,
                ..Config::default()
            }
        }

        proptest! {
            #![proptest_config(config())]

            #[test]
            fn matches_value_path_for_finite_inputs(value in json_value(), typed in typed()) {
                prop_assert_eq!(to_vec(&value).unwrap(), via_value(&value));
                prop_assert_eq!(to_vec(&typed).unwrap(), via_value(&typed));
            }
        }
    }

    #[test]
    fn errors_where_the_value_path_errors() {
        let float_keys: Vec<(Vec<u8>, u8)> = vec![(vec![1], 1)];
        struct VecKeys(Vec<(Vec<u8>, u8)>);
        impl Serialize for VecKeys {
            fn serialize<S: ser::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.collect_map(self.0.iter().map(|(k, v)| (k, v)))
            }
        }
        assert!(serde_json::to_value(VecKeys(float_keys.clone())).is_err());
        assert!(to_vec(&VecKeys(float_keys)).is_err());
        assert_eq!(
            to_vec(&u128::MAX).is_err(),
            serde_json::to_value(u128::MAX).is_err()
        );
    }
}

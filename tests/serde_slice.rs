#![cfg(feature = "serde")]

use cbor_core::{
    DecodeOptions, Error, Format, Strictness, Value,
    serde::{DeserializeError, SerdeError, from_slice},
};
use serde::de::{DeserializeOwned, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fmt::{self, Debug};

// Check against the two-step path on the same revision, not another CBOR dialect.
fn compare<T: DeserializeOwned + Debug + PartialEq>(bytes: &[u8]) {
    let expected = Value::decode(bytes).ok().and_then(|v| v.deserialized::<T>().ok());
    assert_eq!(from_slice::<T>(bytes).ok(), expected, "{bytes:02x?}");
}

fn round_trip<T: Serialize + DeserializeOwned + Debug + PartialEq>(value: T) {
    let bytes = Value::serialized(&value).unwrap().encode();
    assert_eq!(from_slice::<T>(&bytes).unwrap(), value);
    compare::<T>(&bytes);
    for i in 0..bytes.len() {
        assert!(from_slice::<IgnoredAny>(&bytes[..i]).is_err());
    }
}

#[test]
fn borrows_from_the_input_even_through_tags() {
    #[derive(Deserialize)]
    struct Pair<'a> {
        s: &'a str,
        #[serde(borrow, with = "serde_bytes")]
        b: &'a [u8],
    }
    let bytes = [0xa2, 0x61, b'b', 0xc0, 0x42, 1, 2, 0x61, b's', 0xc1, 0x62, b'h', b'i'];
    let pair = from_slice::<Pair>(&bytes).unwrap();
    assert_eq!(pair.s, "hi");
    assert_eq!(pair.b, [1, 2]);
    assert_eq!(pair.s.as_ptr(), bytes[11..].as_ptr());
    assert_eq!(pair.b.as_ptr(), bytes[5..].as_ptr());
}

#[test]
fn shapes() {
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Count(u32);
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Label(char, String);
    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    enum Message {
        A,
        B(Count),
        C(bool, i16),
        D { fields: BTreeMap<String, Option<Label>> },
    }

    round_trip(vec![
        Message::A,
        Message::B(Count(1234)),
        Message::C(false, -24),
        Message::D {
            fields: BTreeMap::from([
                ("x".to_owned(), None),
                ("label".to_owned(), Some(Label('λ', "name".to_owned()))),
            ]),
        },
    ]);
    compare::<Message>(&[0xa1, 0x61, b'A', 0xf6]);
    compare::<Message>(&[0xa1, 0x61, b'A', 1]);
    compare::<Message>(&[0xa1, 0xc0, 0x61, b'B', 1]);
    compare::<Message>(&[0xa1, 0x61, b'C', 0xa0]);
    compare::<Message>(&[0xa1, 0x61, b'D', 0x81, 0xa0]);
    compare::<Message>(&[0xa2, 0x61, b'A', 0xf6, 0x61, b'B', 1]);
    compare::<Message>(&[0x61, b'B']);
    compare::<Option<Option<i8>>>(&[0xc0, 0xc1, 0xf6]);
    compare::<Option<i8>>(&[0xc0, 0xc1, 0x20]);
    compare::<char>(&[0x60]);
    compare::<char>(&[0x62, b'a', b'b']);
}

#[test]
fn numbers_and_tags() {
    round_trip((u128::MAX, i128::MIN, i128::MAX, u64::MAX, i64::MIN));
    for v in [
        -1_i128,
        0,
        23,
        24,
        127,
        128,
        255,
        256,
        i64::MAX as i128,
        u64::MAX as i128,
        u64::MAX as i128 + 1,
        i128::MIN,
        i128::MAX,
    ] {
        let bytes = Value::serialized(&v).unwrap().encode();
        for prefix in [&[][..], &[0xc1][..], &[0xc0, 0xc1][..], &[0xc2, 0xc3][..]] {
            let tagged = [prefix, &bytes].concat();
            compare::<i8>(&tagged);
            compare::<i16>(&tagged);
            compare::<i32>(&tagged);
            compare::<i64>(&tagged);
            compare::<i128>(&tagged);
            compare::<u8>(&tagged);
            compare::<u16>(&tagged);
            compare::<u32>(&tagged);
            compare::<u64>(&tagged);
            compare::<u128>(&tagged);
            compare::<f64>(&tagged);
        }
    }
    // A bignum tag is significant only when directly applied to a byte string.
    for prefix in [&[0xc2, 0xc0][..], &[0xc0, 0xc2][..], &[0xc3, 0xc2][..]] {
        for size in [0, 1, 8, 9, 16, 17] {
            let bytes = [prefix, &[0x40 + size], vec![1; size as usize].as_slice()].concat();
            compare::<i128>(&bytes);
            compare::<u128>(&bytes);
            compare::<serde_bytes::ByteBuf>(&bytes);
        }
    }
}

#[test]
fn float_width_and_bit_pattern() {
    for bytes in [
        &[0x01][..],
        &[0xf9, 0, 0],
        &[0xf9, 0x80, 0],
        &[0xf9, 0x7c, 0],
        &[0xf9, 0x7e, 1],
        &[0xfa, 0x3f, 0x80, 0, 0],
        &[0xfa, 0x3f, 0x80, 0, 1],
        &[0xfb, 0x3f, 0xf0, 0, 0, 0, 0, 0, 1],
    ] {
        let old = Value::decode(bytes).ok();
        let narrow = old.as_ref().and_then(|v| v.deserialized::<f32>().ok());
        let wide = old.as_ref().and_then(|v| v.deserialized::<f64>().ok());
        assert_eq!(
            from_slice::<f32>(bytes).ok().map(f32::to_bits),
            narrow.map(f32::to_bits)
        );
        assert_eq!(from_slice::<f64>(bytes).ok().map(f64::to_bits), wide.map(f64::to_bits));
    }
}

#[test]
fn composite_and_mixed_keys_use_the_complete_encoding() {
    for (first, second) in [
        (&[0x18, 24][..], &[0x20][..]), // encoded order differs from integer or length order
        (&[0x61, b'z'], &[0x62, b'a', b'a']),
        (&[0x81, 1], &[0x81, 2]),
        (&[0xa1, 0, 0], &[0xa1, 0, 1]),
        (&[0xc0, 0], &[0xc1, 0]),
        (&[0xf9, 0, 0], &[0xf9, 0x80, 0]),
    ] {
        for (left, right, valid) in [(first, second, true), (second, first, false), (first, first, false)] {
            let bytes = [&[0xa2][..], left, &[0], right, &[1]].concat();
            assert_eq!(Value::decode(&bytes).is_ok(), valid);
            assert_eq!(from_slice::<IgnoredAny>(&bytes).is_ok(), valid, "{bytes:02x?}");
        }
    }
    compare::<BTreeMap<Vec<i8>, u8>>(&[0xa2, 0x81, 1, 2, 0x81, 2, 3]);
}

#[derive(Deserialize, Debug, PartialEq)]
struct Record {
    #[serde(default)]
    x: u8,
}

#[test]
fn strict_even_for_unknown_fields() {
    compare::<Record>(&[0xa0]);
    compare::<Record>(&[0x81, 1]);
    compare::<Record>(&[0xa1, 0, 1]);
    let prefix = &[0xa2, 0x61, b'x', 1, 0x61, b'y'][..];
    let valid = [prefix, &[0x81, 1]].concat();
    assert_eq!(from_slice::<Record>(&valid).unwrap(), Record { x: 1 });
    for invalid in [
        &[][..],
        &[0xff],
        &[0x18, 1],
        &[0x38, 0],
        &[0x58, 0],
        &[0x61, 0xff],
        &[0x78, 0],
        &[0x98, 0],
        &[0xb8, 0],
        &[0xd8, 0, 0],
        &[0x9f, 0xff],
        &[0xbf, 0xff],
        &[0x5f, 0xff],
        &[0x7f, 0xff],
        &[0x82, 0],
        &[0xa1, 0],
        &[0xa2, 1, 0, 1, 1],
        &[0xa2, 1, 0, 0, 1],
        &[0xf8, 31],
        &[0xfa, 0x3f, 0x80, 0, 0],
        &[0xc2, 0x41, 1],
        &[0xc3, 0x49, 0, 1, 2, 3, 4, 5, 6, 7, 8],
        &[0, 1],
    ] {
        let bytes = [prefix, invalid].concat();
        assert!(Value::decode(&bytes).is_err(), "{bytes:02x?}");
        assert!(from_slice::<Record>(&bytes).is_err(), "{bytes:02x?}");
    }
}

#[test]
fn any_and_simple_values_follow_the_existing_deserializer() {
    for bytes in [
        &[0xe0][..],
        &[0xf4],
        &[0xf5],
        &[0xf6],
        &[0xf7],
        &[0xf8, 32],
        &[0x81, 0xf4],
        &[0xc0, 0x61, b'x'],
        &[0x41, 0xff],
        &[0xc2, 0x49, 1, 2, 3, 4, 5, 6, 7, 8, 9],
        &[0xa1, 0x61, b'x', 0x81, 1],
    ] {
        compare::<serde_json::Value>(bytes);
        compare::<Value<'static>>(bytes);
        assert!(from_slice::<IgnoredAny>(bytes).is_ok());
    }
}

#[test]
fn from_slice_preserves_the_error_category_until_converted() {
    fn read_byte(bytes: &[u8]) -> Result<u8, SerdeError> {
        Ok(from_slice(bytes)?)
    }

    let wrong_type = [0x81, 1];
    let bad_item = [0x81, 0x18, 1];
    let value = from_slice::<u8>(&wrong_type).unwrap_err();
    let decode = from_slice::<u8>(&bad_item).unwrap_err();
    assert!(matches!(value, DeserializeError::Value(_)));
    assert!(matches!(decode, DeserializeError::Decode(Error::NonDeterministic)));
    assert_eq!(read_byte(&wrong_type).unwrap_err().to_string(), value.to_string());
    assert_eq!(read_byte(&bad_item).unwrap_err().to_string(), decode.to_string());
}

#[test]
fn unsupported_options_are_not_ignored() {
    for options in [
        DecodeOptions::new().format(Format::Hex),
        DecodeOptions::new().format(Format::Diagnostic),
        DecodeOptions::new().strictness(Strictness::LENIENT),
        DecodeOptions::new().strictness(Strictness {
            allow_non_shortest_integers: true,
            ..Strictness::STRICT
        }),
    ] {
        assert!(matches!(
            options.deserialize::<u8>(&[1]),
            Err(DeserializeError::Decode(Error::InvalidFormat))
        ));
    }
}

#[test]
fn depth_and_length_limits_apply_to_skipped_items() {
    let opts = DecodeOptions::new().length_limit(1).recursion_limit(2);
    for bytes in [
        &[0xa1, 0x61, b'y', 0x81, 1][..],
        &[0xa1, 0x61, b'y', 0xa1, 1, 2],
        &[0xa1, 0x61, b'y', 0xc0, 0],
    ] {
        assert!(opts.deserialize::<Record>(bytes).is_ok());
    }
    for value in [
        &[0x82, 1, 2][..],
        &[0xa2, 0, 0, 1, 1],
        &[0x42, 1, 2],
        &[0x62, 65, 66],
        &[0x81, 0x80],
        &[0xc0, 0xa0],
        &[0xc1, 0xc0, 0],
        &[0x81, 0xc0, 0],
    ] {
        let bytes = [&[0xa1, 0x61, b'y'][..], value].concat();
        assert!(from_slice::<Record>(&bytes).is_ok(), "{bytes:02x?}");
        assert!(opts.deserialize::<Record>(&bytes).is_err(), "{bytes:02x?}");
    }

    let mut nested = vec![0x81; 200];
    nested.push(0);
    assert!(from_slice::<IgnoredAny>(&nested).is_ok());
    nested.insert(0, 0x81);
    assert!(from_slice::<IgnoredAny>(&nested).is_err());
}

#[derive(Debug, PartialEq)]
struct Hint(Option<usize>);

// A consumer that only looks at the size hint. It deliberately leaves
// all children unread and is still subject to the strict checks.
impl<'de> Deserialize<'de> for Hint {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Inspect;

        impl<'de> Visitor<'de> for Inspect {
            type Value = Hint;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array or map")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, seq: A) -> Result<Hint, A::Error> {
                Ok(Hint(seq.size_hint()))
            }

            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Hint, A::Error> {
                Ok(Hint(map.size_hint()))
            }
        }

        deserializer.deserialize_any(Inspect)
    }
}

#[test]
fn size_hints_respect_the_input_and_budget() {
    let cost = size_of::<Value>();
    for (bytes, len) in [([0x82, 1, 2], 2), ([0xa1, 0, 1], 1)] {
        let opts = DecodeOptions::new().oom_mitigation(2 * cost);
        assert_eq!(opts.deserialize::<Hint>(&bytes).unwrap(), Hint(Some(len)));
        assert_eq!(
            opts.oom_mitigation(2 * cost - 1).deserialize::<Hint>(&bytes).unwrap(),
            Hint(None)
        );
    }
    let opts = DecodeOptions::new().oom_mitigation(cost);
    assert_eq!(opts.deserialize::<Vec<Hint>>(&[0x81, 0x81, 0]).unwrap(), [Hint(None)]);
    for bytes in [
        &[0x9a, 0x3b, 0x9a, 0xca, 0][..],
        &[0xba, 0x3b, 0x9a, 0xca, 0],
        &[0x9b, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff],
    ] {
        assert!(
            DecodeOptions::new()
                .length_limit(u64::MAX)
                .deserialize::<Hint>(bytes)
                .is_err()
        );
    }
}

#[test]
fn visiting_a_prefix_does_not_skip_validation() {
    // A tuple visitor may only ask for its expected elements.
    compare::<(u8,)>(&[0x82, 1, 2]);
    assert!(from_slice::<(u8,)>(&[0x82, 1, 0x18, 0]).is_err());
    assert!(from_slice::<Hint>(&[0xa2, 1, 0, 1, 1]).is_err());
    assert!(from_slice::<Hint>(&[0x81, 0x82, 1]).is_err());
    assert_eq!(
        from_slice::<(Hint, u8)>(&[0x82, 0xa1, 0, 0, 5]).unwrap(),
        (Hint(Some(1)), 5)
    );
}

#[test]
fn a_visitor_cannot_swallow_a_validation_error() {
    struct Catch;

    impl<'de> Deserialize<'de> for Catch {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            deserializer.deserialize_any(Catch)
        }
    }

    impl<'de> Visitor<'de> for Catch {
        type Value = Self;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("an array or map")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self, A::Error> {
            let _ = seq.next_element::<IgnoredAny>();
            Ok(Catch)
        }

        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self, A::Error> {
            let _ = map.next_entry::<IgnoredAny, IgnoredAny>();
            let _ = map.next_entry::<IgnoredAny, IgnoredAny>();
            Ok(Catch)
        }
    }

    assert!(from_slice::<Catch>(&[0x81, 0x18, 1]).is_err());
    assert!(from_slice::<Catch>(&[0x81, 0xa2, 0, 1, 0, 2]).is_err());
    assert!(from_slice::<Catch>(&[0xa2, 1, 0, 0, 1]).is_err());
    assert!(matches!(
        DecodeOptions::new().deserialize::<Catch>(&[0x81, 0x18, 1]),
        Err(DeserializeError::Decode(Error::NonDeterministic))
    ));
}

#[test]
fn visits_values_before_the_end_without_accepting_an_invalid_tail() {
    use std::sync::atomic::{AtomicBool, Ordering};

    static VISITED: AtomicBool = AtomicBool::new(false);
    struct First;

    impl<'de> Deserialize<'de> for First {
        fn deserialize<D: serde::Deserializer<'de>>(de: D) -> Result<Self, D::Error> {
            assert_eq!(u8::deserialize(de)?, 1);
            VISITED.store(true, Ordering::Relaxed);
            Ok(First)
        }
    }

    // A pre-scan or a full intermediate tree would fail before visiting 1.
    assert!(from_slice::<(First, IgnoredAny)>(&[0x82, 1, 0x18, 0]).is_err());
    assert!(VISITED.load(Ordering::Relaxed));
}

#[test]
fn classification_checks_the_rest_of_a_rejected_item() {
    fn check<T: DeserializeOwned>(bytes: &[u8], expected: Error) {
        let options = DecodeOptions::new();
        assert_eq!(options.decode(bytes).unwrap_err(), expected);
        match options.deserialize::<T>(bytes) {
            Err(DeserializeError::Decode(error)) => assert_eq!(error, expected, "{bytes:02x?}"),
            _ => panic!("expected a CBOR error for {bytes:02x?}"),
        }
    }
    for (bytes, expected) in [
        (&[0x81, 0x18, 1][..], Error::NonDeterministic),
        (&[0x83, 0x18, 1], Error::NonDeterministic), // invalid before EOF
        (&[0x81, 0x61], Error::UnexpectedEof),
        (&[0x82, 0x61, b'x', 0xff], Error::Malformed),
        (&[0x81, 0x61, b'x', 0], Error::InvalidFormat),
        (&[0xa2, 0, 0, 0, 1], Error::NonDeterministic),
        (&[0xa2, 0, 0, 0, 0xff], Error::Malformed), // value before key order
        (&[0xa1, 0x61, b'x', 0x81, 0x18, 0], Error::NonDeterministic),
    ] {
        check::<Record>(bytes, expected);
        check::<Vec<u8>>(bytes, expected);
        check::<IgnoredAny>(bytes, expected);
    }
    assert!(matches!(
        DecodeOptions::new().deserialize::<Record>(&[0xa1, 0x61, b'x', 0x80]),
        Err(DeserializeError::Value(_))
    ));
    let error = DecodeOptions::new()
        .recursion_limit(1)
        .deserialize::<Record>(&[0x81, 0x80]);
    assert!(matches!(error, Err(DeserializeError::Decode(Error::NestingTooDeep))));
}

#[test]
fn a_visitor_message_is_not_a_decode_error() {
    struct Reject;
    impl<'de> Deserialize<'de> for Reject {
        fn deserialize<D: serde::Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
            Err(serde::de::Error::custom(Error::NonDeterministic))
        }
    }
    let opts = DecodeOptions::new();
    assert!(matches!(
        opts.deserialize::<Reject>(&[0x81, 1]),
        Err(DeserializeError::Value(_))
    ));
    assert!(matches!(
        opts.deserialize::<Reject>(&[0x81, 0x18, 1]),
        Err(DeserializeError::Decode(Error::NonDeterministic))
    ));
    let bytes = b"\x62hi";
    let borrowed = opts.deserialize::<&str>(bytes).unwrap();
    assert_eq!(borrowed.as_ptr(), bytes[1..].as_ptr());
}

#[test]
fn simple_values_without_serde_equivalent_cannot_be_serialized() {
    let value = Value::simple_value(99);
    assert!(Value::serialized(&value).is_err());
    assert!(Value::serialized(&Value::array([value])).is_err());

    for value in [Value::null(), Value::from(true), Value::from(false)] {
        assert_eq!(Value::serialized(&value).unwrap(), value);
    }
}

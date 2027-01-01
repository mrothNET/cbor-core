//! Randomized tests for the promises the crate makes for any input.
//!
//! By default, every test runs a small number of iterations with a fixed
//! seed, so the result is reproducible. Two environment variables change
//! this:
//!
//! * `FUZZ_SECONDS`: run every test for this time instead.
//! * `FUZZ_SEED`: use another seed.
//!
//! A failure prints the seed and the input. For a longer search:
//!
//! ```sh
//! FUZZ_SECONDS=60 FUZZ_SEED=$RANDOM cargo test --release --all-features --test fuzz
//! ```

use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::time::{Duration, Instant, SystemTime};

use cbor_core::{
    DateTime, DecodeOptions, EncodeFormat, EpochTime, Error, Format, IoError, SequenceDecoder, SequenceWriter,
    Strictness, Value,
};

// --------------- Test runner ---------------

/// A small random number generator (SplitMix64).
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, limit: usize) -> usize {
        (self.next() % limit as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }

    fn pick<T: Copy>(&mut self, items: &[T]) -> T {
        items[self.below(items.len())]
    }

    fn bytes(&mut self, max_len: usize) -> Vec<u8> {
        (0..self.below(max_len + 1)).map(|_| self.next() as u8).collect()
    }

    /// A number that is often close to a power of two, where the length of
    /// the encoding changes.
    fn number(&mut self) -> u64 {
        let number = match self.below(3) {
            0 => self.next(),
            1 => 1 << self.below(64),
            _ => self.pick(&[0, 23, 24, 0xff, 0xffff, 0xffff_ffff, u64::MAX]),
        };
        (number >> self.pick(&[0, 0, 8, 32, 56])).wrapping_add(self.pick(&[0, 0, 1, u64::MAX]))
    }
}

fn variable(name: &str) -> Option<u64> {
    let text = std::env::var(name).ok()?;
    Some(text.parse().unwrap_or_else(|_| panic!("{name} has to be a number")))
}

/// Create inputs with `generate`, and pass them to `check`.
fn fuzz<T: Debug>(generate: impl Fn(&mut Random) -> T, check: impl Fn(&T)) {
    const ITERATIONS: u64 = 5_000;

    let seed = variable("FUZZ_SEED").unwrap_or(0);
    let end = variable("FUZZ_SECONDS").map(|seconds| Instant::now() + Duration::from_secs(seconds));
    let mut random = Random(seed);

    for iteration in 0.. {
        let done = match end {
            Some(end) => Instant::now() >= end,
            None => iteration >= ITERATIONS,
        };
        if done {
            break;
        }

        let input = generate(&mut random);
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| check(&input))) {
            eprintln!("FUZZ_SEED={seed}, iteration {iteration}, input: {input:?}");
            resume_unwind(panic);
        }
    }
}

// --------------- Input ---------------

fn value(random: &mut Random, depth: usize) -> Value<'static> {
    match random.below(if depth == 0 { 9 } else { 12 }) {
        0 | 1 => Value::from(random.number()),
        2 => Value::from(-1 - i128::from(random.number())),
        3 => Value::from(i128::from_ne_bytes(std::array::from_fn(|_| random.next() as u8))),
        4 => match random.below(4) {
            0 => Value::decode_owned([0xf9, random.next() as u8, random.next() as u8]).unwrap(),
            1 => Value::from(random.pick(&[0.0, -0.0, 1.5, 0.1, 1e300, f64::MIN_POSITIVE, f64::NAN, f64::INFINITY])),
            2 => Value::from(f32::from_bits(random.next() as u32)),
            _ => Value::from(f64::from_bits(random.next())),
        },
        5 => Value::from(random.bytes(20)),
        6 | 7 => {
            let chars = [
                'a',
                '"',
                '\'',
                '\\',
                '\n',
                '\0',
                '/',
                '#',
                '\u{7f}',
                '\u{e9}',
                '\u{20ac}',
                '\u{1f600}',
            ];
            Value::from((0..random.below(30)).map(|_| random.pick(&chars)).collect::<String>())
        }
        8 => match random.pick(&[20, 21, 22, 23, 0, 19, 32, 255]) {
            22 => Value::null(),
            number => Value::simple_value(number),
        },
        9 => Value::array(
            (0..random.below(5))
                .map(|_| value(random, depth - 1))
                .collect::<Vec<_>>(),
        ),
        10 => {
            let mut map = Value::map(Vec::<(Value, Value)>::new());
            for _ in 0..random.below(5) {
                map.insert(value(random, depth - 1), value(random, depth - 1));
            }
            map
        }
        _ => {
            // Big integers are covered above. Arbitrary content would not be canonical.
            let number = random.number();
            let number = if number == 2 || number == 3 { 4 } else { number };
            Value::tag(number, value(random, depth - 1))
        }
    }
}

/// Encoded items, most of them damaged.
fn binary(random: &mut Random) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..1 + random.below(2) {
        bytes.extend(value(random, 3).encode());
    }

    for _ in 0..random.below(4) {
        let pos = random.below(bytes.len() + 1);
        // Start bytes of every type, with every kind of length, and the break code
        let head = (random.below(8) << 5) as u8 | random.pick(&[0, 1, 2, 23, 24, 25, 26, 27, 28, 31]);
        match random.below(5) {
            0 => bytes.truncate(pos),
            1 => bytes.insert(pos, head),
            2 if pos < bytes.len() => bytes[pos] = head,
            3 if pos < bytes.len() => bytes[pos] = random.next() as u8,
            4 if pos < bytes.len() => drop(bytes.remove(pos)),
            _ => bytes.extend(random.bytes(4)),
        }
    }
    bytes
}

/// Diagnostic notation, most of it damaged.
fn diagnostic(random: &mut Random) -> String {
    // Complete items that `Value` never prints in this form
    const ITEMS: &[&str] = &[
        "2(h'01')",
        "3(h'0000')",
        "2(h'00010000000000000000')",
        "float'7fc00000'",
        "0x00_ff",
        "-0b0",
        "1.0e999",
        "b64'AQ=='",
        "b64'AQ='",
        "'\\u20ac'",
        "<<1, [2]>>",
        "(_ 'a', h'62')",
        "[_ 1, {_ 2: 3}]",
        "{2: 1, 1: 1}",
        "{1: 1, 1: 2}",
        "/ comment / 1 # comment\n",
    ];
    const TOKENS: &[&str] = &[
        "[",
        "]",
        "{",
        "}",
        "(",
        ")",
        "[_ ",
        "{_ ",
        "(_ ",
        "<<",
        ">>",
        ",",
        ":",
        "-",
        "_",
        ".",
        "0",
        "1",
        "23",
        "0x",
        "0b",
        "0o7",
        "ff",
        "1.5",
        "e9",
        "1.0e999",
        "18446744073709551616",
        "NaN",
        "Infinity",
        "null",
        "true",
        "simple(",
        "float'",
        "7e00",
        "7fc00000",
        "2(",
        "3(",
        "\"",
        "'",
        "h'",
        "b64'",
        "01",
        "AQ",
        "=",
        "\\",
        "\\u00e9",
        "\\ud83d",
        "\u{20ac}",
        "/",
        "#",
        "\n",
        " ",
    ];

    let mut text = match random.below(6) {
        0 => String::new(),
        1 => random.pick(ITEMS).to_string(),
        2 => format!("[{}, {{1: {}}}]", random.pick(ITEMS), random.pick(ITEMS)),
        3 => format!("{:#?}", value(random, 3)),
        _ => format!("{:?}", value(random, 3)),
    };

    for _ in 0..random.below(5) {
        let pos = text
            .char_indices()
            .map(|(pos, _)| pos)
            .nth(random.below(text.len() + 1));
        match (random.below(3), pos) {
            (0, Some(pos)) => drop(text.remove(pos)),
            (_, Some(pos)) => text.insert_str(pos, random.pick(TOKENS)),
            (_, None) => text.push_str(random.pick(TOKENS)),
        }
    }
    text
}

/// RFC 3339 timestamps, some of them damaged.
fn date_time(random: &mut Random) -> String {
    let year = random.pick(&[0, 1, 1600, 1601, 1900, 1969, 1970, 1990, 2024, 9999]);
    let (month, day) = random.pick(&[(1, 1), (2, 28), (2, 29), (6, 30), (12, 31), (13, 1), (4, 31)]);
    let (hour, minute) = random.pick(&[(0, 0), (15, 59), (23, 59), (24, 0), (12, 60)]);
    let second = random.pick(&[0, 1, 59, 60, 61]);
    let fraction = random.pick(&["", "", ".5", ".000000001", ".999999999", ".1234567890", "."]);
    let offset = random.pick(&["Z", "z", "+00:00", "-00:01", "-08:00", "+23:59", "-23:59", "+24:00", ""]);
    let mut text = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}{fraction}{offset}");

    for _ in 0..random.below(3) {
        let chars: Vec<_> = text.char_indices().map(|(pos, _)| pos).collect();
        if !chars.is_empty() && random.one_in(2) {
            text.remove(random.pick(&chars));
        }
        let chars: Vec<_> = text.char_indices().map(|(pos, _)| pos).chain([text.len()]).collect();
        let char = random.pick(&[
            '0',
            '9',
            '+',
            '-',
            ':',
            '.',
            'T',
            'Z',
            ' ',
            '\u{e9}',
            '\u{20ac}',
            '\u{1f600}',
        ]);
        text.insert(random.pick(&chars), char);
    }
    text
}

// --------------- Checks ---------------

const LENIENT: DecodeOptions = DecodeOptions::new().strictness(Strictness::LENIENT);

/// A value is canonical if it survives a strict round trip.
fn assert_canonical(value: &Value) {
    let bytes = value.encode();
    assert_eq!(Value::decode(&bytes).as_ref(), Ok(value));
}

/// Call everything that interprets a value. The result does not matter, but
/// nothing may panic.
fn access(value: &Value) {
    let _ = (value.data_type(), value.len(), value.to_f32(), value.to_f64());
    let _ = (value.to_u8(), value.to_u64(), value.to_u128(), value.to_usize());
    let _ = (value.to_i8(), value.to_i64(), value.to_i128(), value.to_isize());
    let _ = (value.as_str(), value.as_bytes(), value.as_array(), value.as_tag());

    if let Ok(time) = value.to_system_time() {
        let _ = (DateTime::try_from(time), EpochTime::try_from(time));
    }

    #[cfg(feature = "chrono")]
    let _ = chrono::DateTime::<chrono::Utc>::try_from(value);
    #[cfg(feature = "time")]
    let _ = time::OffsetDateTime::try_from(value);
    #[cfg(feature = "jiff")]
    let _ = jiff::Zoned::try_from(value);
    #[cfg(feature = "serde")]
    let _ = Value::serialized(value);
}

// --------------- Tests ---------------

#[test]
fn values_survive_every_format() {
    fuzz(
        |random| value(random, 4),
        |value| {
            assert_canonical(value);
            access(value);
            assert_eq!(Value::decode_hex(value.encode_hex()).as_ref(), Ok(value));
            assert_eq!(format!("{value:?}").parse().as_ref(), Ok(value));
            assert_eq!(format!("{value:#?}").parse().as_ref(), Ok(value));

            for (encode, decode) in [
                (EncodeFormat::Binary, Format::Binary),
                (EncodeFormat::Hex, Format::Hex),
                (EncodeFormat::Diagnostic, Format::Diagnostic),
                (EncodeFormat::DiagnosticPretty, Format::Diagnostic),
            ] {
                let mut writer = SequenceWriter::new(Vec::new(), encode);
                writer.write_items([value, value]).unwrap();
                let bytes = writer.into_inner();
                let items: Result<Vec<_>, _> = DecodeOptions::new().format(decode).sequence_decoder(&bytes).collect();
                assert_eq!(items, Ok(vec![value.clone(), value.clone()]), "{encode:?}");
            }
        },
    );
}

#[test]
fn binary_input() {
    fuzz(binary, |bytes| {
        let strict = Value::decode(bytes);

        // There is only one accepted encoding for a value.
        if let Ok(value) = &strict {
            assert_eq!(&value.encode(), bytes);
            assert_eq!(LENIENT.decode(bytes).as_ref(), Ok(value));
            access(value);
        }

        // Lenient input is normalized.
        if let Ok(value) = LENIENT.decode(bytes) {
            assert_canonical(&value);
        }

        // Every way to decode has the same result.
        let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        assert_eq!(Value::decode_hex(&hex), strict);
        assert_eq!(Value::decode_owned(bytes), strict);

        #[cfg(feature = "serde")]
        assert_eq!(
            cbor_core::serde::from_slice::<serde::de::IgnoredAny>(bytes).is_ok(),
            strict.is_ok()
        );
    });
}

#[test]
fn diagnostic_input() {
    fuzz(diagnostic, |text| {
        let strict = text.parse::<Value>();
        let lenient = LENIENT.format(Format::Diagnostic).decode(text);

        if let Ok(value) = &strict {
            assert_canonical(value);
            assert_eq!(format!("{value:?}").parse().as_ref(), Ok(value));
            assert_eq!(lenient.as_ref(), Ok(value));
            access(value);
        }

        if let Ok(value) = &lenient {
            assert_canonical(value);
        }
    });
}

#[test]
fn sequences_end() {
    fn assert_ends<T>(format: Format, input: &[u8], items: impl Iterator<Item = Result<T, Error>>) {
        // Every item needs at least one byte.
        let items: Vec<_> = items.take(input.len() + 2).collect();
        assert!(items.len() <= input.len() + 1, "{format:?}: endless");

        let first_error = items.iter().position(|item| item.is_err());
        assert!(
            first_error.is_none_or(|pos| pos + 1 == items.len()),
            "{format:?}: items after an error"
        );
    }

    fuzz(
        |random| {
            let format = random.pick(&[Format::Binary, Format::Hex, Format::Diagnostic]);
            let input = match format {
                Format::Diagnostic => [diagnostic(random), diagnostic(random)].join(",").into_bytes(),
                Format::Hex => {
                    let mut hex: Vec<u8> = binary(random)
                        .iter()
                        .flat_map(|b| format!("{b:02x}").into_bytes())
                        .collect();
                    if !hex.is_empty() && random.one_in(3) {
                        let pos = random.below(hex.len());
                        hex[pos] = random.pick(b"0f x");
                        hex.truncate(random.below(hex.len()) + 1);
                    }
                    hex
                }
                _ => binary(random),
            };
            (format, input)
        },
        |(format, input)| {
            for strictness in [Strictness::STRICT, Strictness::LENIENT] {
                let options = DecodeOptions::new().format(*format).strictness(strictness);
                assert_ends(*format, input, options.sequence_decoder(input));

                let reader = options.sequence_reader(input.as_slice());
                let reader = reader.map(|item| match item {
                    Ok(value) => Ok(value),
                    Err(IoError::Data(error)) => Err(error),
                    Err(IoError::Io(error)) => panic!("{error}"),
                });
                assert_ends(*format, input, reader);
            }
        },
    );

    assert_eq!(SequenceDecoder::new(b"").count(), 0);
}

#[test]
fn date_time_input() {
    fuzz(date_time, |text| {
        let value = Value::tag(0, text.as_str());
        access(&value);

        // Every valid time that SystemTime can represent survives a round trip.
        if DateTime::try_from(text.as_str()).is_ok()
            && let Ok(time) = value.to_system_time()
        {
            let value = Value::from(DateTime::try_from(time).unwrap());
            assert_eq!(value.to_system_time(), Ok(time));
        }
    });
}

#[test]
fn epoch_time_input() {
    fuzz(
        |random| match random.below(3) {
            0 => Value::tag(1, random.number()),
            1 => Value::tag(1, f64::from_bits(random.next())),
            _ => Value::tag(
                1,
                (random.next() % 253_402_300_800) as f64 + random.pick(&[0.0, 0.5, 0.999_999_999_9]),
            ),
        },
        |value| {
            access(value);

            if let Ok(time) = value.to_system_time() {
                assert!(time >= SystemTime::UNIX_EPOCH);
                assert!(DateTime::try_from(time).is_ok(), "{value:?}");
            }
        },
    );
}

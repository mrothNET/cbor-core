# Changelog

## 0.11.1 - 2027-01-01

### Fixed

- Pretty-printed diagnostic notation (`{:#?}` and `EncodeFormat::DiagnosticPretty`) no longer has a trailing comma in arrays and maps. It was not valid, and could not be parsed again.

## 0.11.0 - 2027-01-01

### Added

- With the `serde` feature, `serde::from_slice` and `DecodeOptions::deserialize` read one strict binary item directly into a Rust type. Text and byte strings can borrow from the input. Skipped fields are validated without building an intermediate `Value` tree. Both return `DeserializeError` to distinguish malformed input from a valid item of the wrong type.

### Changed

- `cbor2diag` example accepts multiple hex arguments, concatenated into one input before decoding.
- The serde `deserialize_any` path no longer maps arbitrary CBOR simple values to a `u8`. Null and booleans are handled as before; any other simple value now reports an incompatible value instead of being silently turned into a number. Serializing such a value is an error, too.
- `DateTime` follows RFC 3339 more closely. It rejects signs inside of number fields and years with more than four digits. The time offset is taken into account for leap seconds and for the range of valid dates.
- Diagnostic notation rejects non-canonical big integers such as `2(h'01')` with `Error::NonDeterministic`, unless `Strictness::allow_oversized_bigints` is set. Before, they were encoded to bytes that the decoder rejects.
- Diagnostic notation rejects decimal floats that are too large (they became `Infinity`) and wrong base64 padding.
- `EpochTime` values that encode differently are no longer equal or ordered as equal: an integer sorts before a float for the same time. `EpochTime` also implements `Hash`.

### Fixed

- Converting a float epoch time to `chrono` and `jiff` types failed if its fraction rounds up to a full second.

## 0.10.3 - 2027-01-01

### Fixed

- `Value::to_system_time` could panic on valid date/time text that `SystemTime` cannot represent on the current platform: dates before 1601 on Windows and before 1970 on `wasm32-unknown-unknown`. It now returns `Error::InvalidValue`.

## 0.10.2 - 2027-01-01

### Fixed

- Malformed date/time text with multi-byte characters could cause a panic in `Value::to_system_time` and in the `DateTime` conversions. It is now reported as `Error::InvalidFormat`.
- `SequenceDecoder` and `SequenceReader` could return the same data error forever. Both now end after the first data error.
- Parsing very long integers in diagnostic notation took excessive time. Binary, octal, and hexadecimal integers now convert in linear time; decimal integers are limited to 100,000 digits.
- `DecodeOptions::length_limit` now also applies to diagnostic notation.

## 0.10.1 - 2026-06-01

### Fixed

- Builds again on the declared MSRV (Rust 1.88). Two spots used inferred array length syntax (`[0; _]`), which was only stabilized in Rust 1.89.

## 0.10.0 - 2026-05-28

### Changed

- The serde `Serializer` and `Deserializer` behind `Value::serialized` / `Value::deserialized` now report `is_human_readable() == false`. Types that adapt their representation to the format now use their compact binary form instead of a text form. This can change the encoded bytes for such types compared to earlier releases.

## 0.9.2 - 2026-05-20

### Added

- `From<&DateTime>`, `From<&TextString>`, and `From<&ByteString>` for `Value`, each borrowing the inner data instead of copying it.
- `ValueKey` now converts from the same inputs that build a `Value`, including owned `String`, `Vec<u8>`, `Array`, `Map`, and `char`. References (`&str`, `&[u8]`, `&Value`, `&[Value]`, `&BTreeMap`, and so on) keep borrowing; only tag-valued keys (`&DateTime`) need the small allocation a CBOR tag requires.

## 0.9.1 - 2026-05-07

### Added

- `Value::from_str_slice(&'a str)` and `Value::from_byte_slice(&'a [u8])`: `const` constructors for borrowing text and byte strings.
- `Strictness` type and `DecodeOptions::strictness` builder to opt in to decoding non-deterministic or indefinite-length input. Presets `Strictness::STRICT` (the default) and `Strictness::LENIENT`; tolerated deviations are normalized while decoding so that re-encoding produces canonical bytes. The diagnostic-notation parser honors the same policy.

### Changed

- The strict decoder now reports an indefinite-length encoding as `Error::NonDeterministic` instead of `Error::Malformed`. This aligns it with the rest of the determinism checks gated by `Strictness`. Other ill-formed uses of `info == 31` (major 0, 1, 6, or a stray break code at top level) remain `Error::Malformed`.

### Fixed

- The decoder previously accepted an 8-byte tag 2 / tag 3 big integer payload even though such a value fits into a `u64` and must be encoded as a normal integer. The boundary is now correctly enforced (canonical big integers have at least 9 payload bytes).

## 0.9.0 - 2026-05-05

### Added

- `From<char> for Value` to convert a char into a `Value`.
- Lifetime parameter on `Value`: text and byte strings are now `Cow<'a, str>` / `Cow<'a, [u8]>`. Most code keeps working unchanged because `Value<'a>` is covariant in `'a`. Conversions from owned inputs (`String`, `Vec<u8>`, integers, etc.) and values read from an `io::Read` stream live as `Value<'static>`; conversions from a `&str` / `&[u8]` reference carry that reference's lifetime. Use `Value<'static>` in struct fields when only owned values are stored.
- Zero-copy binary decoding from a slice. When `DecodeOptions::decode`, `Value::decode`, or `SequenceDecoder` is fed a `&[u8]`, decoded text and byte strings borrow directly from the input instead of allocating. Hex and `io::Read` input paths still own (the bytes have to be transformed or read into a buffer).
- `Array<'a>`, `Map<'a>`, and `ValueKey<'a>` carry the same lifetime so that arrays, maps, and lookup keys can hold or reference borrowed strings.
- `From<std::str::Utf8Error> for Error`
- `TextString<'a>` and `ByteString<'a>` helper types wrapping `Cow<'a, str>` and `Cow<'a, [u8]>`. They mirror the role of `Array` and `Map`: a single `impl Into<TextString>` / `impl Into<ByteString>` bound on `Value::text_string` / `Value::byte_string` accepts both owned and borrowed inputs while preserving the borrow.
- `Value::into_owned()` consumes a `Value<'a>` and returns a `Value<'b>` that borrows nothing from the original input; borrowed strings are copied, owned data is moved through.
- `Value::to_owned()` is the `&self` counterpart: clones into a fresh `Value<'b>` while leaving the source intact.
- `DecodeOptions::decode_owned()` and `Value::decode_owned()` decodes a binary CBOR slice directly into an owned `Value`, equivalent to `Value::decode(&bytes)?.into_owned()` but skipping the borrowed intermediate.

### Changed

- `Value::decode` and `DecodeOptions::decode` now take `&T` where `T: AsRef<[u8]> + ?Sized` (instead of `impl AsRef<[u8]>`). Callers passing an owned `Vec<u8>` or `String` need to add `&`. `Value::decode_hex` and `Value::read_*` keep their by-value parameter.
- `DecodeOptions::sequence_decoder` likewise takes `&T` with an explicit lifetime.
- `Value::text_string` now takes `impl Into<TextString<'a>>` (was `impl Into<String>`); `Value::byte_string` now takes `impl Into<ByteString<'a>>` (was `impl Into<Vec<u8>>`). All previously accepted inputs still work, and `&str` / `&[u8]` / `&[u8; N]` references now borrow zero-copy instead of being copied.

## 0.8.0 - 2026-04-26

### Added

- `Value::serialized` and `Value::deserialized` replace the free functions `serde::to_value` / `serde::from_value`.

### Changed

- The serde error type was renamed from `cbor_core::serde::Error` to `SerdeError`, and its single message field is public (`pub String`).

### Removed

- Free functions `cbor_core::serde::to_value` and `cbor_core::serde::from_value` removed. Use `Value::serialized(&x)` and `value.deserialized()` instead.

## 0.7.1 - 2026-04-22

### Added

- `EncodeFormat` enum for selecting CBOR output format on `SequenceWriter`. Variants: `Binary`, `Hex`, `Diagnostic`, and `DiagnosticPretty`.
- `From<Format> for EncodeFormat`, so any existing `SequenceWriter::new(w, Format::X)` call site continues to compile unchanged.
- `From<Value> for ValueKey`, so an owned `Value` (for example a `const` key) can be passed directly to `Value::get`/`Index`/etc. without taking a reference.

### Changed

- `SequenceWriter::new` now accepts `impl Into<EncodeFormat>` instead of `Format` and drops the `const fn` marker.
- `cbor2diag` example emits pretty-printed diagnostic notation.


## 0.7.0 — 2026-04-20

### Added

- `DecodeOptions` type for configuring a decode: input format, recursion limit, length limit, and OOM-mitigation budget.
- `Format` enum (`Binary`, `Hex`, `Diagnostic`) selecting the syntax.
- Diagnostic notation is now a first-class input: `DecodeOptions::decode` / `read_from` accept it when `Format::Diagnostic` is selected.
- `SequenceDecoder<'a>` and `SequenceReader<R>` iterator types for decoding CBOR sequences, created via `DecodeOptions::sequence_decoder` and `DecodeOptions::sequence_reader`. Items are back-to-back in binary/hex and comma-separated in diagnostic notation; a trailing comma is accepted. `SequenceDecoder::new` and `DecodeOptions::sequence_decoder` accept any `&impl AsRef<[u8]>`, so `&[u8]`, `&Vec<u8>`, `&[u8; N]`, `&str`, and `&String` all work without a manual `.as_bytes()`.
- `SequenceWriter<W>` for streaming encoding of CBOR sequences. The format is selected with the `Format` enum: in diagnostic notation the writer inserts `, ` between items; in binary and hex items are concatenated with no separator. Methods: `new`, `write_item`, `write_items`, `write_pairs`, `get_ref`, `get_mut`, `into_inner`. `write_pairs` takes `(&Value, &Value)` and emits them as two consecutive items, matching `&BTreeMap::iter()` so a map held in a `Value` streams directly into a sequence.
- `Array::from_sequence` builds an array from any `IntoIterator<Item = Value>`.
- `Array::try_from_sequence` builds an array from any `IntoIterator<Item = Result<Value, E>>`, short-circuiting on the first error. Consumes `SequenceDecoder` (`E = Error`) and `SequenceReader` (`E = IoError`) directly.
- `Map::from_pairs` builds a map from a lazy iterator of key/value pairs. Auto-sorts; duplicate keys silently overwrite (last write wins).
- `Map::try_from_pairs` is the strict variant that returns `Err(Error::NonDeterministic)` on the first duplicate key.
- `Map::from_sequence` builds a map from a CBOR sequence of alternating key/value items. Rejects odd counts with `Error::UnexpectedEof`; rejects duplicate or out-of-order keys with `Error::NonDeterministic`, matching the binary decoder.
- `Map::try_from_sequence` is the fallible-input variant. Takes any `IntoIterator<Item = Result<Value, E>>` where `E: From<Error>`, so a single call consumes a `SequenceDecoder` or `SequenceReader` and surfaces both iterator errors and determinism violations through one return type.
- `Value::new()` constructor, inferring the variant from the input type. Delegates to `TryFrom`; panics for types whose `TryFrom` impl can fail (e.g. date/time).
- `Value::byte_string()` constructor, accepting any `impl Into<Vec<u8>>`.
- `Value::text_string()` constructor, accepting any `impl Into<String>`.
- `Value::simple_value()` constructor for simple values from a raw `u8`. Usable in `const` context; panics for the reserved range 24-31.
- `const` constructors for scalar `Value` variants: `Value::from_bool`, `Value::from_u64`, `Value::from_i64`, `Value::from_f32`, `Value::from_f64`, and `Value::from_payload` (non-finite float from a 53-bit payload). `u128`/`i128` are intentionally omitted (the big-integer path allocates).
- `Float::with_payload()` constructs a non-finite float from a 53-bit payload (§2.3.4.2), stored in shortest CBOR form.
- `Float::to_payload()` returns the 53-bit non-finite payload as `Result<u64>` (inverse of `Float::with_payload`); `Err(Error::InvalidValue)` for finite values.
- `Float::from_f32()` and `Float::from_f64()`: `const` counterparts of `Float::from`/`Float::new`.
- `Display` impl for `Value`, forwarding to `Debug` (CBOR::Core diagnostic notation).
- `Display` and `std::error::Error` implementations for `IoError`.
- `ValueKey` accepts array- and map-valued keys zero-copy: `&[Value]`, `&Vec<Value>`, `&[Value; N]`, `&Array`, `&Map`, and `&BTreeMap` now bypass the full-`Value` allocation that was previously required to use a composite key.
- Optional `jiff` feature: conversions between `jiff::Timestamp`/`jiff::Zoned` and `DateTime`/`EpochTime`/`Value`.

### Changed

- `DataType::name()` now returns `"BigInt"` instead of `"Bigint"`.
- Diagnostic-notation parsing now enforces the nesting depth limit. New `Error::NestingTooDeep` variant, returned by the parser and the decoder (which previously used `LengthTooLarge`).
- `DecodeOptions::decode` (and thus `Value::decode` / `Value::decode_hex` / `FromStr`) now rejects trailing data with `Error::InvalidFormat`. In `Format::Diagnostic` trailing whitespace and comments are still accepted; nothing else is. Use `DecodeOptions::sequence_decoder` to read multi-item CBOR sequences from a slice.
- `DecodeOptions::read_from` in `Format::Diagnostic` consumes whitespace, comments, and an optional top-level separator comma after the value, so repeated calls pull successive items from a sequence. Binary and hex streams are unchanged: only the item's own bytes are consumed.
- `Value::write_to()` and `Value::write_hex_to()` now return `std::io::Result<()>` instead of `IoResult<()>`. Encoding a `Value` cannot fail with a CBOR data error, so the custom error type served no purpose on the write side.


## 0.6.0 — 2026-04-14

### Added

- `FromStr` for `Value`: parse CBOR diagnostic notation (Section 2.3.6) via `"...".parse::<Value>()`. Supports integers in multiple bases with `_` separators, arbitrary-precision integers, floats (decimal, scientific, `float'hex'`, `NaN`, `Infinity`), text and byte strings (hex, base64, single-quoted, embedded `<<...>>`), arrays, maps, tags, simple values, and comments.
- `Debug` output for floats now matches ECMAScript `Number.toString`, so diagnostic text round-trips through `format!("{value:?}").parse()`.
- `Error::InvalidBase64` for base64 parse failures in diagnostic notation.
- `Value::insert()` inserts into a map, or shift-inserts into an array when the key is a valid `0..=len` index. Always returns `None` for arrays; panics on out-of-bounds array index or non-array/non-map receiver.
- `Value::remove()` removes an element by index (arrays) or key (maps). Arrays panic on out-of-bounds index; maps return `None` for a missing key.
- `Value::append()` pushes a value to the end of an array in O(1). Panics on non-array.
- `Value::contains()` tests whether an array index is in range or a map contains a key; `false` for all other types.
- `Value::len()` returns `Some` for arrays and maps, `None` for all other types.
- `ValueKey` type: the parameter type for `Value::get()`, `Value::get_mut()`, `Value::remove()`, `Value::contains()`, and `Index`/`IndexMut`. Accepts integers, `&str`, `&[u8]`, `&Value`, and primitive CBOR types via `Into<ValueKey>`.

### Changed

- `Value::get()` and `Value::get_mut()` now accept `impl Into<ValueKey>` instead of `impl Into<Value>`. Lookups with `&str`/`&[u8]` no longer allocate a full `Value` to compare against map keys.

## 0.5.0 — 2026-04-06

### Added

- Optional `serde` feature: `Serialize`/`Deserialize` impls for `Value`, plus `serde::to_value()` and `serde::from_value()` for converting between Rust types and `Value` via serde.
- Optional `crypto-bigint` feature: `From`/`TryFrom` conversions between `Value` and `crypto_bigint::Uint`/`Int`/`NonZero`.
- Optional `rug` feature: `From`/`TryFrom` conversions between `Value` and `rug::Integer`.
- Optional `chrono` feature: conversions between `chrono::DateTime` and `DateTime`/`EpochTime`/`Value`.
- Optional `time` feature: conversions between `time::UtcDateTime`/`time::OffsetDateTime` and `DateTime`/`EpochTime`/`Value`.
- Optional `half` feature: `From`/`TryFrom` conversions between `Float`/`Value` and `half::f16`.
- Decoder hardening against malicious input: recursion depth limit, collection length limit, and enhanced OOM mitigation with tracked allocation budgets.
- `Debug` for `Value` outputs CBOR::Core diagnostic notation (Section 2.3.6), with `{:#?}` pretty-printing for arrays and maps.

### Changed

- Streaming methods (`read_from`, `write_to`, `read_hex_from`, `write_hex_to`) now return `IoResult` instead of `Result`, separating I/O errors from data errors.
- `Error` is now `Copy` and no longer wraps `io::Error`.
- `Error::IncompatibleType` now carries a `DataType` payload indicating the actual type encountered.
- `InvalidEncoding` split into `Malformed` (structurally broken CBOR) and `NonDeterministic` (valid but not canonical).
- New error variants: `InvalidHex`, `InvalidFormat`, `InvalidValue`.

## 0.4.0 — 2026-04-05

### Changed

- `Value::read_from()` and `Value::write_to()` now accept `impl Read`/`impl Write` instead of `&mut impl Read`/`&mut impl Write`, consistent with `read_hex_from()` and `write_hex_to()`.

## 0.3.0 — 2026-04-04

### Added

- Date/time support: `DateTime` helper, `Value::date_time()`, and `DataType::DateTime`.
- Epoch time support: `EpochTime` helper, `Value::epoch_time()`, and `DataType::EpochTime`.
- `Value::to_system_time()` converts time values to `SystemTime`.
- Optional `num-bigint` feature: `From`/`TryFrom` conversions between `Value` and `num_bigint::BigInt`/`BigUint`.

### Changed

- `to_uN()` and `to_iN()` are no longer `const fn`.
- Integer accessors now accept non-canonical big integers (short byte strings, leading zeros).

## 0.2.0 — 2026-04-01

### Added

- Hex encoding/decoding via `encode_hex`, `decode_hex`, `write_hex_to`, and `read_hex_from`.
- `Value::take()` and `Value::replace()` for moving values out of mutable references.
- `Value` implements `Index` and `IndexMut` for arrays (by integer) and maps (by key).
- Accessor methods (`to_*`, `as_*`, `into_*`) now see through tags transparently, including custom tags on big integers.

### Changed

- `decode()` accepts `impl AsRef<[u8]>` instead of `&[u8]`.
- `encode()` pre-allocates exact capacity for the output buffer.

### Removed

- `Integer` is no longer part of the public API; use `From` conversions on `Value` instead.
- `Value::integer()` constructor removed; use `Value::from()` instead.

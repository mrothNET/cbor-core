# cbor-core

[![crates.io](https://img.shields.io/crates/v/cbor-core.svg)](https://crates.io/crates/cbor-core)
[![docs.rs](https://img.shields.io/docsrs/cbor-core)](https://docs.rs/cbor-core)
[![CI](https://github.com/mrothNET/cbor-core/actions/workflows/ci.yml/badge.svg)](https://github.com/mrothNET/cbor-core/actions/workflows/ci.yml)

Deterministic CBOR for Rust, with a focus on security and correctness.

CBOR is a compact binary format with a data model similar to JSON, but it
allows several encodings of the same value. That gets in the way when data
is signed, hashed, or compared. This crate implements
[CBOR::Core](https://www.ietf.org/archive/id/draft-rundgren-cbor-core-25.html),
a profile of [RFC 8949](https://www.rfc-editor.org/rfc/rfc8949.html) with
exactly one encoding per value.

- **Deterministic:** The same data always results in the same bytes.
- **Strict, but configurable:** Any other encoding is rejected by default.
  Each rule can be relaxed; such input is then normalized.
- **Zero-copy:** Strings decoded from a byte slice borrow from the input.
- **Robust:** Made for untrusted input, with limits on nesting, length, and
  memory.
- **Exact:** Integers of any size, unchanged NaN payloads, and no silent
  truncation of numbers.
- **Lean:** No unsafe code and no mandatory dependencies.

## Installation

```sh
cargo add cbor-core
```

Add `--features serde` to convert your own types.

## Example

```rust
use cbor_core::{DecodeOptions, Strictness, Value, map};

let value = map! { "to" => "alice", "amount" => 100 };
let bytes = value.encode();
assert_eq!(Value::decode(&bytes), Ok(value));

// The number 100, encoded longer than necessary
let input = b"\x19\x00\x64";

// By default, this is an error.
assert!(Value::decode(input).is_err());

// On request, it is accepted and normalized.
let lenient = DecodeOptions::new().strictness(Strictness::LENIENT);
assert_eq!(lenient.decode(input), Ok(Value::from(100)));
```

`Value` holds any CBOR item, including tags and maps with arbitrary keys.
It can be built, inspected, and modified in place. The
[documentation](https://docs.rs/cbor-core) has examples for all of this.

## Your own types

With the `serde` feature, your types convert to CBOR and back:

```rust
use cbor_core::{Value, serde::from_slice};
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Payment<'a> {
    to: &'a str,
    amount: u64,
}

let payment = Payment { to: "alice", amount: 100 };

let bytes = Value::serialized(&payment).unwrap().encode();
assert_eq!(from_slice::<Payment>(&bytes).unwrap(), payment);
```

`from_slice` reads strictly and directly into the target type, without
building a `Value` first. `DecodeOptions::deserialize` does the same with
your own limits. To read lenient input into your types, decode it to a
`Value` and use `Value::deserialized`.

## Security

The decoder is made for data from untrusted sources:

- **No ambiguity:** In strict mode, there is only one accepted encoding for
  a value. Nobody can change the bytes of a signed or hashed item without
  changing its content.
- **Bounded resources:** Nesting depth, lengths, and the memory reserved in
  advance are limited. The defaults are generous; lower them if you know
  how large your data can get.
- **Errors instead of surprises:** Truncated input, trailing bytes, invalid
  UTF-8, and duplicate map keys are reported as errors.
- **Memory safety:** The crate forbids unsafe code.

Please report vulnerabilities
[privately on GitHub](https://github.com/mrothNET/cbor-core/security/advisories/new),
not as a public issue.

## Configuring the decoder

`DecodeOptions` controls what the decoder accepts:

| Setting           | Default           | Purpose                                                      |
| ----------------- | ----------------- | ------------------------------------------------------------ |
| `strictness`      | everything strict | Which deviations from the deterministic encoding are allowed |
| `recursion_limit` | 200               | Nesting depth of arrays, maps, and tags                      |
| `length_limit`    | 1 billion         | Length of strings, arrays, and maps                          |
| `oom_mitigation`  | 100 MB            | Memory reserved before the data has arrived                  |
| `format`          | binary            | Binary, hexadecimal, or diagnostic notation                  |

`Strictness` has a switch for each rule: integers and floats that are not
in their shortest form, oversized big integers, unsorted map keys,
duplicate map keys, and indefinite lengths.

## More features

- Diagnostic notation, the readable text form of CBOR, can be printed and
  parsed. This is handy for logs, tests, and configuration.
- CBOR sequences (RFC 8742) can be read and written item by item.
- Input can come from byte slices or any `io::Read` source.

Optional integrations with other crates:

| Cargo feature   | Adds                                                                   |
| --------------- | ---------------------------------------------------------------------- |
| `serde`         | `Serialize` and `Deserialize` support for `Value` and your own types   |
| `chrono`        | Conversions for `chrono::DateTime`                                     |
| `time`          | Conversions for `time::UtcDateTime` and `time::OffsetDateTime`         |
| `jiff`          | Conversions for `jiff::Timestamp` and `jiff::Zoned`                    |
| `half`          | Conversions for `half::f16`                                            |
| `num-bigint`    | Conversions for `num_bigint::BigInt` and `BigUint`                     |
| `crypto-bigint` | Conversions for `crypto_bigint::Uint`, `Int`, and `NonZero`            |
| `rug`           | Conversions for `rug::Integer`                                         |

## Status

The API is not stable yet. Breaking changes only come with a new minor
version (0.x) and are listed in the [changelog](CHANGELOG.md);
[NEWS.md](NEWS.md) has a short summary.

CBOR::Core is an individual Internet-Draft, not an RFC. This crate follows
revision 25 and passes all of its test vectors.

Background on design decisions is in [DESIGN-NOTES.md](DESIGN-NOTES.md).

## License

MIT

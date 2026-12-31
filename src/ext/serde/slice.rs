//! Decode a single strict, binary item directly into a Serde visitor.

use std::borrow::Cow;

use serde::Deserialize;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

use super::{EnumAccessImpl, SerdeError, Source, ValueDeserializer};
use crate::{
    DataType, DecodeOptions, Error, Format, Strictness, Value,
    codec::HeadOrStop,
    decode_options::Item,
    io::SliceReader,
    tag::{NEG_BIG_INT, POS_BIG_INT},
};

/// Deserialize one strict binary CBOR item without building a [`Value`] tree.
///
/// Text and byte strings may borrow from `bytes`. Collections are read
/// as requested by the visitor. The decoder also validates any unread
/// entries, including values of unknown fields. A visitor can see a
/// prefix before a later error is discovered. Only a successful return
/// means the entire input was validated.
///
/// See [`DecodeOptions::deserialize`] to configure limits.
///
/// # Errors
///
/// Returns an error for invalid or non-deterministic CBOR, trailing
/// bytes, a limit violation, or a value incompatible with `T`.
///
/// ```
/// use cbor_core::serde::from_slice;
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct Message<'a> {
///     text: &'a str,
/// }
///
/// let input = b"\xa1\x64text\x62hi";
/// let message: Message = from_slice(input).unwrap();
/// assert_eq!(message.text, "hi");
/// assert_eq!(message.text.as_ptr(), input[7..].as_ptr());
/// ```
pub fn from_slice<'de, T: Deserialize<'de>>(bytes: &'de [u8]) -> Result<T, SerdeError> {
    DecodeOptions::new().deserialize(bytes)
}

impl DecodeOptions {
    /// Like [`from_slice`], with configurable limits.
    ///
    /// Only [`Format::Binary`] and [`Strictness::STRICT`] are supported.
    /// For other settings, use [`Self::decode`] and [`Value::deserialized`].
    ///
    /// The recursion and length limits also apply to skipped items.
    /// [`Self::oom_mitigation`] bounds speculative collection size hints
    /// using the size of a [`Value`] per child. Set it to zero to withhold
    /// non-empty hints. This cannot bound the allocations or stack usage
    /// of `T`'s own `Deserialize` implementation.
    ///
    /// # Errors
    ///
    /// In addition to the errors of [`from_slice`], returns an error for
    /// an unsupported format or strictness policy.
    ///
    /// ```
    /// use cbor_core::DecodeOptions;
    ///
    /// let options = DecodeOptions::new().length_limit(2).recursion_limit(1);
    /// assert_eq!(options.deserialize::<Vec<u8>>(&[0x82, 1, 2]).unwrap(), [1, 2]);
    /// assert!(options.deserialize::<Vec<u8>>(&[0x83, 1, 2, 3]).is_err());
    /// ```
    pub fn deserialize<'de, T: Deserialize<'de>>(&self, bytes: &'de [u8]) -> Result<T, SerdeError> {
        if self.format != Format::Binary || self.strictness != Strictness::STRICT {
            return Err(SerdeError("direct deserialization requires strict binary CBOR".into()));
        }
        let mut reader = SliceReader(bytes);
        let value = with_item(self, &mut reader, |item| T::deserialize(ValueDeserializer(item)))?;
        if !reader.0.is_empty() {
            return Err(Error::InvalidFormat.into());
        }
        Ok(value)
    }
}

enum Input<'r, 'de> {
    Scalar(Value<'de>),
    Array(Children<'r, 'de>),
    Map(Children<'r, 'de>),
}

// A visitor can stop early, including without calling the deserializer
// at all. The caller of the visitor owns the cursor and finishes the item.
fn with_item<'de, T>(
    options: &DecodeOptions,
    reader: &mut SliceReader<'de>,
    visit: impl FnOnce(&mut Input<'_, 'de>) -> Result<T, SerdeError>,
) -> Result<T, SerdeError> {
    let mut depth = options.recursion_limit;
    let mut tag = None;
    let mut input = loop {
        let head = match HeadOrStop::read_from(reader)? {
            HeadOrStop::Definite(head) => head,
            HeadOrStop::Indefinite(_) => return Err(Error::NonDeterministic.into()),
            HeadOrStop::Break => return Err(Error::Malformed.into()),
        };
        let child_depth = depth.checked_sub(1).ok_or(Error::NestingTooDeep);
        match options.decode_head(head, reader, options.oom_mitigation)? {
            Item::Scalar(mut value) => {
                // Only the innermost tag, directly on bytes, can affect
                // determinism or the mapping to a Rust number.
                if let Some(number @ (POS_BIG_INT | NEG_BIG_INT)) = tag
                    && matches!(value, Value::ByteString(_))
                {
                    value = options.finish_tag(number, value)?;
                }
                break Input::Scalar(value);
            }
            Item::Tag(number) => {
                depth = child_depth?;
                tag = Some(number);
            }
            Item::Array(n) => break Input::Array(Children::new(options, reader, child_depth?, n, false)?),
            Item::Map(n) => break Input::Map(Children::new(options, reader, child_depth?, n, true)?),
        }
    };

    let result = visit(&mut input)?;
    if let Input::Array(children) | Input::Map(children) = &mut input {
        children.finish()?;
    }
    Ok(result)
}

struct Children<'r, 'de> {
    options: DecodeOptions,
    reader: &'r mut SliceReader<'de>,
    remaining: usize,            // individual items, including both keys and values
    previous: Option<&'de [u8]>, // None for arrays, empty slice before the first key
    hint: bool,
    failed: bool,
}

impl<'r, 'de> Children<'r, 'de> {
    fn new(
        options: &DecodeOptions,
        reader: &'r mut SliceReader<'de>,
        depth: u16,
        len: u64,
        map: bool,
    ) -> crate::Result<Self> {
        let len = usize::try_from(len).or(Err(Error::LengthTooLarge))?;
        let width = if map { 2 } else { 1 };
        // Each child needs at least one byte. Check before multiplying
        // or exposing a length to a visitor that may reserve immediately.
        if len > reader.0.len() / width {
            return Err(Error::UnexpectedEof);
        }
        let remaining = len * width;
        let mut options = options.clone();
        options.recursion_limit = depth;
        let hint = remaining <= options.oom_mitigation / size_of::<Value>();
        if hint {
            options.oom_mitigation -= remaining * size_of::<Value>();
        }
        Ok(Self {
            options,
            reader,
            remaining,
            previous: map.then_some(&[]),
            hint,
            failed: false,
        })
    }

    fn child<T>(&mut self, visit: impl FnOnce(&mut Input<'_, 'de>) -> Result<T, SerdeError>) -> Result<T, SerdeError> {
        // A custom visitor may catch an error. Never resume from a
        // partially read item or overlook a rejected key in that case.
        if self.failed || self.remaining == 0 {
            return Err(Error::Malformed.into());
        }
        self.failed = true;
        let start = self.reader.0;
        let result = with_item(&self.options, self.reader, visit)?;
        if let Some(previous) = self.previous
            && self.remaining.is_multiple_of(2)
        {
            // Strict CBOR::Core key order is lexicographic on complete
            // encodings. Both slices borrow the input, even for compound keys.
            let key = &start[..start.len() - self.reader.0.len()];
            if key <= previous {
                return Err(Error::NonDeterministic.into());
            }
            self.previous = Some(key);
        }
        self.remaining -= 1;
        self.failed = false;
        Ok(result)
    }

    fn finish(&mut self) -> Result<(), SerdeError> {
        while self.remaining != 0 {
            self.child(|_| Ok(()))?;
        }
        Ok(())
    }
}

impl<'de> SeqAccess<'de> for Children<'_, 'de> {
    type Error = SerdeError;

    fn next_element_seed<T: DeserializeSeed<'de>>(&mut self, seed: T) -> Result<Option<T::Value>, SerdeError> {
        if self.remaining == 0 {
            return Ok(None);
        }
        self.child(|item| seed.deserialize(ValueDeserializer(item))).map(Some)
    }

    fn size_hint(&self) -> Option<usize> {
        self.hint.then_some(self.remaining)
    }
}

impl<'de> MapAccess<'de> for Children<'_, 'de> {
    type Error = SerdeError;

    fn next_key_seed<K: DeserializeSeed<'de>>(&mut self, seed: K) -> Result<Option<K::Value>, SerdeError> {
        if !self.remaining.is_multiple_of(2) {
            return Err(SerdeError("next_key_seed called before next_value_seed".into()));
        }
        if self.remaining == 0 {
            return Ok(None);
        }
        self.child(|item| seed.deserialize(ValueDeserializer(item))).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, SerdeError> {
        if self.remaining.is_multiple_of(2) {
            return Err(SerdeError("next_value_seed called before next_key_seed".into()));
        }
        self.child(|item| seed.deserialize(ValueDeserializer(item)))
    }

    fn size_hint(&self) -> Option<usize> {
        self.hint.then_some(self.remaining / 2)
    }
}

impl<'de> Source<'de> for &mut Input<'_, 'de> {
    fn kind(&self) -> DataType {
        match self {
            Input::Scalar(v) => v.untagged().data_type(),
            Input::Array(_) => DataType::Array,
            Input::Map(_) => DataType::Map,
        }
    }

    fn scalar(&self) -> Result<&Value<'_>, SerdeError> {
        match self {
            Input::Scalar(v) => Ok(v),
            _ => Err(Error::IncompatibleType(self.kind()).into()),
        }
    }

    fn text(&self) -> Result<&'de str, SerdeError> {
        if let Input::Scalar(v) = self
            && let Value::TextString(Cow::Borrowed(s)) = v.untagged()
        {
            return Ok(s);
        }
        Err(Error::IncompatibleType(self.kind()).into())
    }

    fn bytes(&self) -> Result<&'de [u8], SerdeError> {
        if let Input::Scalar(v) = self
            && let Value::ByteString(Cow::Borrowed(b)) = v.untagged()
        {
            return Ok(b);
        }
        Err(Error::IncompatibleType(self.kind()).into())
    }

    fn visit_seq<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, SerdeError> {
        match self {
            Input::Array(children) => visitor.visit_seq(children),
            _ => Err(SerdeError(format!("expected array, got {}", self.kind().name()))),
        }
    }

    fn visit_map<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, SerdeError> {
        match self {
            Input::Map(children) => visitor.visit_map(children),
            _ => Err(SerdeError(format!("expected map, got {}", self.kind().name()))),
        }
    }

    fn visit_enum<V: Visitor<'de>>(self, visitor: V) -> Result<V::Value, SerdeError> {
        match self {
            Input::Scalar(_) if self.kind() == DataType::Text => {
                visitor.visit_enum(de::value::StrDeserializer::new(self.text()?))
            }
            Input::Map(children) if children.remaining == 2 => {
                let variant = children.child(|key| key.text())?;
                children.child(|value| visitor.visit_enum(EnumAccessImpl { variant, value }))
            }
            _ => Err(SerdeError(format!(
                "expected string or single-entry map for enum, got {}",
                self.kind().name()
            ))),
        }
    }
}

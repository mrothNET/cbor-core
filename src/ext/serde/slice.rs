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

/// Failure to decode the CBOR item or to convert it into the target type.
#[derive(Debug, Clone)]
pub enum DeserializeError {
    /// The input is not one strict CBOR item under the selected options.
    Decode(Error),
    /// The item is valid, but the target type could not deserialize it.
    Value(SerdeError),
}

impl std::fmt::Display for DeserializeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Decode(e) => e.fmt(f),
            Self::Value(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for DeserializeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Decode(e) => Some(e),
            Self::Value(e) => Some(e),
        }
    }
}

impl From<DeserializeError> for SerdeError {
    fn from(error: DeserializeError) -> Self {
        match error {
            DeserializeError::Decode(e) => e.into(),
            DeserializeError::Value(e) => e,
        }
    }
}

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
/// [`DeserializeError::Decode`] takes precedence even if the visitor
/// rejects the item before reaching the invalid bytes. The decoder
/// finishes checking the item without calling the visitor again.
/// [`DeserializeError::Value`] means the complete item was valid CBOR
/// but could not be deserialized as `T`.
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
pub fn from_slice<'de, T: Deserialize<'de>>(bytes: &'de [u8]) -> Result<T, DeserializeError> {
    DecodeOptions::new().deserialize_classified(bytes)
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
        self.deserialize_classified(bytes).map_err(Into::into)
    }

    /// Like [`Self::deserialize`], but distinguish decoding errors from
    /// errors returned by the target type.
    ///
    /// # Errors
    ///
    /// [`DeserializeError::Decode`] takes precedence even if the visitor
    /// rejects the item before reaching the invalid bytes. The decoder
    /// finishes checking the item without calling the visitor again.
    /// Unsupported options also give a decode error ([`Error::InvalidFormat`]).
    /// [`DeserializeError::Value`] means the complete item was valid CBOR.
    ///
    /// ```
    /// use cbor_core::{DecodeOptions, Error, serde::DeserializeError};
    ///
    /// let options = DecodeOptions::new();
    /// let wrong_type = options.deserialize_classified::<u8>(&[0x81, 0]);
    /// assert!(matches!(wrong_type, Err(DeserializeError::Value(_))));
    /// let bad_item = options.deserialize_classified::<u8>(&[0x81, 0x18, 0]);
    /// assert!(matches!(bad_item, Err(DeserializeError::Decode(Error::NonDeterministic))));
    /// ```
    pub fn deserialize_classified<'de, T: Deserialize<'de>>(&self, bytes: &'de [u8]) -> Result<T, DeserializeError> {
        if self.format != Format::Binary || self.strictness != Strictness::STRICT {
            return Err(DeserializeError::Decode(Error::InvalidFormat));
        }
        let mut reader = SliceReader(bytes);
        let result = with_item(self, &mut reader, |item| T::deserialize(ValueDeserializer(item)))
            .map_err(DeserializeError::Decode)?;
        if !reader.0.is_empty() {
            return Err(DeserializeError::Decode(Error::InvalidFormat));
        }
        result.map_err(DeserializeError::Value)
    }
}

enum Input<'r, 'de> {
    Scalar(Value<'de>),
    Array(Children<'r, 'de>),
    Map(Children<'r, 'de>),
}

// A visitor can stop early, including without calling the deserializer
// at all. Keep its return value (including a possible Serde error)
// separate from the structural result until the item has been checked.
fn with_item<'de, T>(
    options: &DecodeOptions,
    reader: &mut SliceReader<'de>,
    visit: impl FnOnce(&mut Input<'_, 'de>) -> T,
) -> crate::Result<T> {
    let mut depth = options.recursion_limit;
    let mut tag = None;
    let mut input = loop {
        let head = match HeadOrStop::read_from(reader)? {
            HeadOrStop::Definite(head) => head,
            HeadOrStop::Indefinite(_) => return Err(Error::NonDeterministic),
            HeadOrStop::Break => return Err(Error::Malformed),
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

    let result = visit(&mut input);
    if let Input::Array(children) | Input::Map(children) = &mut input {
        children.finish()?;
    }
    Ok(result)
}

struct Children<'r, 'de> {
    options: DecodeOptions,
    reader: &'r mut SliceReader<'de>,
    remaining: usize,            // unread array elements or map keys
    previous: Option<&'de [u8]>, // None for arrays, empty slice before the first key
    pending: Option<&'de [u8]>,  // map key awaiting its value
    hint: bool,
    failure: Option<Error>,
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
        // Do not expose an impossible length to a visitor. Still read
        // available children: an earlier error may take precedence over EOF.
        let mut options = options.clone();
        options.recursion_limit = depth;
        let hint = len <= reader.0.len() / width && len <= options.oom_mitigation / size_of::<Value>() / width;
        if hint {
            options.oom_mitigation -= len * width * size_of::<Value>();
        }
        Ok(Self {
            options,
            reader,
            remaining: len,
            previous: map.then_some(&[]),
            pending: None,
            hint,
            failure: None,
        })
    }

    fn read<T>(&mut self, visit: impl FnOnce(&mut Input<'_, 'de>) -> T) -> crate::Result<T> {
        let start = self.reader.0;
        let result = with_item(&self.options, self.reader, visit)?;
        if let Some(key) = self.pending.take() {
            // As in the tree decoder, check ordering after the value.
            // Strict order is lexicographic on the complete encoded keys.
            if self.previous.is_some_and(|previous| key <= previous) {
                return Err(Error::NonDeterministic);
            }
            self.previous = Some(key);
        } else {
            self.remaining -= 1;
            if self.previous.is_some() {
                self.pending = Some(&start[..start.len() - self.reader.0.len()]);
            }
        }
        Ok(result)
    }

    fn child<T>(&mut self, visit: impl FnOnce(&mut Input<'_, 'de>) -> Result<T, SerdeError>) -> Result<T, SerdeError> {
        // A custom visitor may catch a Serde error, but cannot recover
        // from a structural error or replace it with its own message.
        if let Some(error) = self.failure {
            return Err(error.into());
        }
        self.read(visit).map_err(|error| {
            self.failure = Some(error);
            SerdeError::from(error)
        })?
    }

    fn finish(&mut self) -> crate::Result<()> {
        if let Some(error) = self.failure {
            return Err(error);
        }
        while self.remaining != 0 || self.pending.is_some() {
            self.read(|_| ())?;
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
        if self.pending.is_some() {
            return Err(SerdeError("next_key_seed called before next_value_seed".into()));
        }
        if self.remaining == 0 {
            return Ok(None);
        }
        self.child(|item| seed.deserialize(ValueDeserializer(item))).map(Some)
    }

    fn next_value_seed<V: DeserializeSeed<'de>>(&mut self, seed: V) -> Result<V::Value, SerdeError> {
        if self.pending.is_none() {
            return Err(SerdeError("next_value_seed called before next_key_seed".into()));
        }
        self.child(|item| seed.deserialize(ValueDeserializer(item)))
    }

    fn size_hint(&self) -> Option<usize> {
        self.hint.then_some(self.remaining)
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
            Input::Map(children) if children.remaining == 1 => {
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

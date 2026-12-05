//! Config values with a short form: a single string instead of a list or a map.

use serde::Deserialize;
use serde::de::value::{MapAccessDeserializer, SeqAccessDeserializer};
use serde::de::{self, Deserializer, MapAccess, SeqAccess, Unexpected, Visitor};
use std::fmt;
use std::marker::PhantomData;

/// Reads a value written either as a string, turned into a `T` by `short`, or as a list of its items.
pub(super) fn string_or_seq<'de, D, T>(desr: D, expecting: &'static str, short: fn(&str) -> T) -> Result<T, D::Error>
where
  D: Deserializer<'de>,
  T: Deserialize<'de>
{
  desr.deserialize_any(StringOr::<T, T> { long: Long::Seq, expecting, short, long_type: PhantomData })
}

/// Reads a value written either as a string, turned into a `T` by `short`, or as a map read as an `L`.
pub(super) fn string_or_map<'de, D, L, T>(desr: D, expecting: &'static str, short: fn(&str) -> T) -> Result<T, D::Error>
where
  D: Deserializer<'de>,
  L: Deserialize<'de> + Into<T>
{
  desr.deserialize_any(StringOr::<L, T> { long: Long::Map, expecting, short, long_type: PhantomData })
}

/// The shape of the long form.
enum Long {
  Seq,
  Map
}

struct StringOr<L, T> {
  long: Long,
  expecting: &'static str,
  short: fn(&str) -> T,
  long_type: PhantomData<L>
}

impl<'de, L, T> Visitor<'de> for StringOr<L, T>
where
  L: Deserialize<'de> + Into<T>
{
  type Value = T;

  fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str(self.expecting) }

  fn visit_str<E: de::Error>(self, v: &str) -> Result<T, E> { Ok((self.short)(v)) }

  fn visit_seq<S: SeqAccess<'de>>(self, seq: S) -> Result<T, S::Error> {
    match self.long {
      Long::Seq => L::deserialize(SeqAccessDeserializer::new(seq)).map(Into::into),
      Long::Map => Err(de::Error::invalid_type(Unexpected::Seq, &self))
    }
  }

  fn visit_map<M: MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
    match self.long {
      Long::Map => L::deserialize(MapAccessDeserializer::new(map)).map(Into::into),
      Long::Seq => Err(de::Error::invalid_type(Unexpected::Map, &self))
    }
  }
}

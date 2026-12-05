//! A serde visitor that follows a path of parts down to the value at its end.

use crate::scan::parts::Part;
use serde::de::{self, Deserialize, DeserializeSeed, Deserializer, IgnoredAny, MapAccess, SeqAccess, Unexpected,
                Visitor};
use std::marker::PhantomData;

/// Reads the value at the end of `parts` as a `T`, skipping everything else.
pub struct NthElement<'p, T> {
  parts: &'p [Part],
  value: PhantomData<T>
}

impl<'p, T> NthElement<'p, T> {
  /// Panics if `parts` is empty.
  pub fn new(parts: &'p [Part]) -> NthElement<'p, T> {
    assert!(!parts.is_empty(), "a path has at least one part");
    NthElement { parts, value: PhantomData }
  }

  fn part(&self) -> &'p Part { &self.parts[0] }
  fn remains(&self) -> &'p [Part] { &self.parts[1 ..] }
}

impl<'de, T: Deserialize<'de>> Visitor<'de> for NthElement<'_, T> {
  type Value = T;

  fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
    write!(formatter, "a part that is {:?}", self.part())
  }

  fn visit_map<V>(self, mut map: V) -> std::result::Result<Self::Value, V::Error>
  where
    V: MapAccess<'de>
  {
    let expected_key = match self.part() {
      Part::Map(key) => key,
      _ => return Err(de::Error::invalid_type(Unexpected::Map, &self))
    };

    let mut got_val: Option<T> = None;

    while let Some(key) = map.next_key::<String>()? {
      if key == *expected_key {
        let nth = if self.remains().is_empty() {
          map.next_value()?
        } else {
          map.next_value_seed(NthElement::new(self.remains()))?
        };

        got_val = Some(nth);
        break;
      } else {
        map.next_value::<IgnoredAny>()?;
      }
    }

    while let Some((IgnoredAny, IgnoredAny)) = map.next_entry()? {}

    // `missing_field` only takes a static name.
    got_val.ok_or_else(|| de::Error::custom(format!("missing field `{}`", expected_key)))
  }

  fn visit_seq<V>(self, mut seq: V) -> std::result::Result<Self::Value, V::Error>
  where
    V: SeqAccess<'de>
  {
    let n = match self.part() {
      Part::Seq(n) => *n,
      _ => return Err(de::Error::invalid_type(Unexpected::Seq, &self))
    };

    for i in 0 .. n {
      if seq.next_element::<IgnoredAny>()?.is_none() {
        return Err(de::Error::invalid_length(i, &self));
      }
    }

    let nth = if self.remains().is_empty() {
      seq.next_element()?.ok_or_else(|| de::Error::invalid_length(n, &self))?
    } else {
      seq.next_element_seed(NthElement::new(self.remains()))?.ok_or_else(|| de::Error::invalid_length(n, &self))?
    };

    while let Some(IgnoredAny) = seq.next_element()? {}

    Ok(nth)
  }
}

impl<'de, T: Deserialize<'de>> DeserializeSeed<'de> for NthElement<'_, T> {
  type Value = T;

  fn deserialize<D>(self, deserializer: D) -> std::result::Result<Self::Value, D::Error>
  where
    D: Deserializer<'de>
  {
    deserializer.deserialize_any(self)
  }
}

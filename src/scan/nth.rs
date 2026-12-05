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

#[cfg(test)]
mod test {
  use super::NthElement;
  use crate::scan::parts::parse_path;
  use serde::de::DeserializeSeed;

  fn nth(json: &str, path: &str) -> Result<String, String> {
    let parts = parse_path(path);
    NthElement::<String>::new(&parts)
      .deserialize(&mut serde_json::Deserializer::from_str(json))
      .map_err(|e| e.to_string())
  }

  #[test]
  fn follows_keys_and_indexes() {
    let json = r#"{"skip": {"deep": [1, 2]}, "a": [{"b": "x"}, {"b": "y", "c": "z"}], "after": 1}"#;
    assert_eq!(nth(json, "a.1.b").unwrap(), "y");
    assert_eq!(nth(json, "a.1.c").unwrap(), "z");
    assert_eq!(nth(r#"["p", "q", "r"]"#, "2").unwrap(), "r");
  }

  #[test]
  fn reports_what_isnt_there() {
    assert!(nth(r#"{"a": 1}"#, "b").unwrap_err().contains("missing field `b`"));
    assert!(nth(r#"["p"]"#, "3").unwrap_err().contains("invalid length 1"), "too short to skip to it");
    assert!(nth(r#"["p"]"#, "1").unwrap_err().contains("invalid length 1"), "nothing at it");
    assert!(nth(r#"[["p"]]"#, "0.1").unwrap_err().contains("invalid length 1"), "nested");
  }

  #[test]
  fn reports_the_wrong_shape() {
    let err = nth(r#"{"a": 1}"#, "0").unwrap_err();
    assert!(err.contains("invalid type: map, expected a part that is Seq(0)"), "{}", err);
    let err = nth(r#"["p"]"#, "a").unwrap_err();
    assert!(err.contains("invalid type: sequence, expected a part that is Map(\"a\")"), "{}", err);
  }
}

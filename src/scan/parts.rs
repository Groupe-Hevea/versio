//! Targets for finding a version in a file.

use serde::de::{self, Deserialize, Deserializer, Visitor};
use serde::ser::{Serialize, Serializer};
use std::fmt;

/// The parts of a dotted path such as `package.version`: the numbers index sequences, the rest are keys.
pub fn parse_path(path: &str) -> Vec<Part> { path.split('.').map(parse_part).collect() }

fn parse_part(part: &str) -> Part {
  match part.parse() {
    Ok(i) => Part::Seq(i),
    Err(_) => Part::Map(part.to_string())
  }
}

#[derive(Clone, Debug)]
pub enum Part {
  Seq(usize),
  Map(String)
}

pub fn is_match_str(key: &str, part: Option<&Part>) -> bool {
  if let Some(Part::Map(k)) = part { key == k } else { false }
}

impl<'de> Deserialize<'de> for Part {
  fn deserialize<D: Deserializer<'de>>(desr: D) -> std::result::Result<Part, D::Error> {
    struct PartVisitor;

    impl Visitor<'_> for PartVisitor {
      type Value = Part;

      fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result { formatter.write_str("a target part") }

      // The narrower numbers come through these: serde forwards them by default.
      fn visit_i64<E: de::Error>(self, v: i64) -> std::result::Result<Self::Value, E> { index(v) }
      fn visit_i128<E: de::Error>(self, v: i128) -> std::result::Result<Self::Value, E> { index(v) }
      fn visit_u64<E: de::Error>(self, v: u64) -> std::result::Result<Self::Value, E> { index(v) }
      fn visit_u128<E: de::Error>(self, v: u128) -> std::result::Result<Self::Value, E> { index(v) }

      fn visit_f64<E: de::Error>(self, v: f64) -> std::result::Result<Self::Value, E> {
        if v.fract() != 0.0 || !v.is_finite() {
          return Err(E::custom(format!("invalid index {}: an index is a whole number", v)));
        }
        // Out of range, the conversion saturates: still refused.
        index(v as i128)
      }

      fn visit_str<E: de::Error>(self, v: &str) -> std::result::Result<Self::Value, E> { Ok(Part::Map(v.to_string())) }
    }

    desr.deserialize_any(PartVisitor)
  }
}

/// The index of a sequence.
fn index<N, E>(v: N) -> std::result::Result<Part, E>
where
  N: TryInto<usize> + PartialOrd + Default + fmt::Display,
  E: de::Error
{
  let why = if v < N::default() { "an index can't be negative" } else { "too large" };
  let shown = v.to_string();
  v.try_into().map(Part::Seq).map_err(|_| E::custom(format!("invalid index {}: {}", shown, why)))
}

impl Serialize for Part {
  fn serialize<S: Serializer>(&self, ser: S) -> std::result::Result<S::Ok, S::Error> {
    match self {
      Part::Seq(v) => v.serialize(ser),
      Part::Map(v) => v.serialize(ser)
    }
  }
}

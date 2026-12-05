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

#[cfg(test)]
mod test {
  use super::{Part, is_match_str, parse_path};

  fn part(json: &str) -> Result<Part, String> { serde_json::from_str(json).map_err(|e| e.to_string()) }

  #[test]
  fn paths_split_into_keys_and_indexes() {
    let parts = parse_path("tool.versions.2.number");
    let shown: Vec<_> = parts.iter().map(|p| format!("{:?}", p)).collect();
    assert_eq!(shown, ["Map(\"tool\")", "Map(\"versions\")", "Seq(2)", "Map(\"number\")"]);
    assert!(is_match_str("tool", parts.first()));
    assert!(!is_match_str("2", parts.get(2)), "an index is no key");
    assert!(!is_match_str("tool", None));
  }

  #[test]
  fn parts_read_from_config() {
    assert!(matches!(part("\"version\""), Ok(Part::Map(k)) if k == "version"));
    assert!(matches!(part("3"), Ok(Part::Seq(3))));
    assert!(matches!(part("3.0"), Ok(Part::Seq(3))), "a whole float is an index");
    assert!(matches!(part("18446744073709551615"), Ok(Part::Seq(n)) if n == usize::MAX));
  }

  #[test]
  fn bad_indexes_are_refused() {
    assert!(part("-1").unwrap_err().contains("invalid index -1: an index can't be negative"));
    assert!(part("1.5").unwrap_err().contains("invalid index 1.5: an index is a whole number"));
    assert!(part("1e40").unwrap_err().contains("too large"));
    assert!(part("-1e40").unwrap_err().contains("can't be negative"));
    assert!(part("true").unwrap_err().contains("expected a target part"));
  }

  #[test]
  fn parts_write_back_as_they_were_read() {
    let parts = vec![Part::Map("a".into()), Part::Seq(1)];
    assert_eq!(serde_json::to_string(&parts).unwrap(), r#"["a",1]"#);
  }
}

//! Versions of the projects, and their arithmetic.

use crate::errors::{Context as _, Result};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::Deserialize;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::fmt;

/// A `major.minor.patch` version.
///
/// It keeps the text it was parsed from: a version that isn't bumped is shown and written back as it was read, even
/// when it isn't canonical (`01.2.3`). A bumped version is canonical. Versions compare by their numbers only.
#[derive(Clone, Debug)]
pub struct Version {
  parts: [u32; 3],
  raw: String
}

impl Version {
  pub fn parse(v: &str) -> Result<Version> {
    let parts: Vec<u32> = v
      .split('.')
      .map(parse_part)
      .collect::<Result<_>>()
      .with_context(|| format!("Couldn't split {} into parts", v))?;
    let [major, minor, patch] = parts[..] else { bail!("Not a 3-part version: {}", v) };
    Ok(Version { parts: [major, minor, patch], raw: v.to_string() })
  }

  fn from_parts(parts: [u32; 3]) -> Version {
    let [major, minor, patch] = parts;
    Version { parts, raw: format!("{}.{}.{}", major, minor, patch) }
  }

  pub fn major(&self) -> u32 { self.parts[0] }
  pub fn minor(&self) -> u32 { self.parts[1] }
  pub fn as_str(&self) -> &str { &self.raw }
  pub fn into_string(self) -> String { self.raw }

  /// The version that follows this one after changes of the given size: `Size::Fail` has none, nor a part that
  /// would overflow.
  pub fn bump(&self, size: Size) -> Result<Version> {
    let [major, minor, patch] = self.parts;
    let next = |part: u32| part.checked_add(1).ok_or_else(|| bad!("Can't bump the {} part of version {}.", size, self));
    let parts = match size {
      Size::Major => [next(major)?, 0, 0],
      Size::Minor => [major, next(minor)?, 0],
      Size::Patch => [major, minor, next(patch)?],
      Size::None | Size::Empty => self.parts,
      Size::Fail => bail!("Unparseable conventional commit encountered.")
    };
    Ok(Version::from_parts(parts))
  }
}

/// A part of a version: ASCII digits only (`u32` parsing alone also takes a leading `+`), within `u32`.
fn parse_part(part: &str) -> Result<u32> {
  if !part.bytes().all(|b| b.is_ascii_digit()) {
    bail!("invalid digit found in string");
  }
  Ok(part.parse()?)
}

impl fmt::Display for Version {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result { f.write_str(&self.raw) }
}

impl PartialEq for Version {
  fn eq(&self, other: &Version) -> bool { self.parts == other.parts }
}

impl Eq for Version {}

impl PartialOrd for Version {
  fn partial_cmp(&self, other: &Version) -> Option<Ordering> { Some(self.cmp(other)) }
}

impl Ord for Version {
  fn cmp(&self, other: &Version) -> Ordering { self.parts.cmp(&other.parts) }
}

/// The "size" of the commit is a measure of "how much" to increment a project's version number based on the
/// significance of its changes. There are currently six sizes from smallest to largest:
///
/// - **Empty**: The project was untouched, so the version will not change.
/// - **None**: Non-altering / cosmetic changes were made. The new version of the project is operationally
///   identical to the old version, or close enough to make no difference. The version number will not change.
/// - **Patch**: Bugs were fixed and/or slightly-more-than-cosmetic changes were made; the new version of the
///   project is fully backwards-compatible with the old, and probably operationally similar. The "patch" part
///   of the version number will increment.
/// - **Minor**: New features were added and/or other significant changes were made; the new version of the
///   project is backwards-compatible with the old, but possibly expanded or operationally dissimilar. The
///   "minor" part of the version number will be incremented, and the "patch" part will be reset.
/// - **Major**: Breaking changes were made: anything from pruning APIs to a full restructuring of the code; the
///   new version of the project is incompatible with the the old version, and can't be expected to act as a
///   drop-in replacement. The "major" part of the version number will be incremented, and other parts reset.
/// - **Fail**: A change occured to the project that could not be understood. No changes will be made to any
///   version numbers; in fact, the entire process is prematurely halted.
#[derive(Copy, Clone, Debug, PartialEq, Eq, JsonSchema, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Size {
  Fail,
  Major,
  Minor,
  Patch,
  None,
  Empty
}

impl Size {
  pub fn is_failure(&self) -> bool { matches!(self, Size::Fail) }
}

impl fmt::Display for Size {
  fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
    match self {
      Size::Major => write!(f, "major"),
      Size::Minor => write!(f, "minor"),
      Size::Patch => write!(f, "patch"),
      Size::None => write!(f, "none"),
      Size::Fail => write!(f, "fail"),
      Size::Empty => write!(f, "empty")
    }
  }
}

impl PartialOrd for Size {
  fn partial_cmp(&self, other: &Size) -> Option<Ordering> { Some(self.cmp(other)) }
}

impl Ord for Size {
  fn cmp(&self, other: &Size) -> Ordering { self.rank().cmp(&other.rank()) }
}

impl Size {
  /// The place of the size in the order: a failure outranks everything, an empty change nothing.
  fn rank(&self) -> u8 {
    match self {
      Size::Empty => 0,
      Size::None => 1,
      Size::Patch => 2,
      Size::Minor => 3,
      Size::Major => 4,
      Size::Fail => 5
    }
  }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(try_from = "String")]
pub enum RelativeSize {
  Match,
  Exact(Size)
}

impl TryFrom<String> for RelativeSize {
  type Error = String;

  fn try_from(v: String) -> std::result::Result<RelativeSize, String> {
    match v.as_str() {
      "match" => Ok(RelativeSize::Match),
      "major" => Ok(RelativeSize::Exact(Size::Major)),
      "minor" => Ok(RelativeSize::Exact(Size::Minor)),
      "patch" => Ok(RelativeSize::Exact(Size::Patch)),
      "none" => Ok(RelativeSize::Exact(Size::None)),
      _ => Err(format!("unknown relative size \"{}\", expected one of match, major, minor, patch, none", v))
    }
  }
}

impl JsonSchema for RelativeSize {
  fn schema_name() -> Cow<'static, str> { "RelativeSize".into() }
  fn json_schema(_gen: &mut SchemaGenerator) -> Schema { json_schema!({ "type": "string" }) }
}

impl RelativeSize {
  pub fn convert(&self, size: Size) -> Size {
    if size == Size::Empty {
      Size::Empty
    } else {
      match self {
        Self::Match => size,
        Self::Exact(s) => *s
      }
    }
  }
}

#[cfg(test)]
mod test {
  use super::{Size, Version};
  use crate::errors::{Context as _, Result};
  use crate::mark::Mark;
  use std::cmp::Ordering;

  // The string arithmetic that `Version` replaces, kept to show that both agree.

  fn old_parts(v: &str) -> Result<[u32; 3]> {
    let parts: Vec<_> = v
      .split('.')
      .map(|p| p.parse())
      .collect::<std::result::Result<_, _>>()
      .with_context(|| format!("Couldn't split {} into parts", v))?;
    if parts.len() != 3 {
      return err!("Not a 3-part version: {}", v);
    }
    Ok([parts[0], parts[1], parts[2]])
  }

  fn old_less_than(v1: &str, v2: &str) -> Result<bool> {
    let p1 = old_parts(v1)?;
    let p2 = old_parts(v2)?;
    Ok(p1[0] < p2[0] || (p1[0] == p2[0] && (p1[1] < p2[1] || (p1[1] == p2[1] && p1[2] < p2[2]))))
  }

  fn old_apply(size: Size, v: &str) -> Result<String> {
    let parts = old_parts(v)?;
    Ok(match size {
      Size::Major => format!("{}.{}.{}", parts[0] + 1, 0, 0),
      Size::Minor => format!("{}.{}.{}", parts[0], parts[1] + 1, 0),
      Size::Patch => format!("{}.{}.{}", parts[0], parts[1], parts[2] + 1),
      Size::None => format!("{}.{}.{}", parts[0], parts[1], parts[2]),
      Size::Empty => format!("{}.{}.{}", parts[0], parts[1], parts[2]),
      Size::Fail => bail!("Unparseable conventional commit encountered.")
    })
  }

  fn old_version_sort(a: &str, b: &str) -> Ordering {
    let p1 = old_parts(a);
    let p2 = old_parts(b);

    if let Ok(p1) = p1 {
      if let Ok(p2) = p2 {
        if p1[0] < p2[0] {
          Ordering::Greater
        } else if p1[0] > p2[0] {
          Ordering::Less
        } else if p1[1] < p2[1] {
          Ordering::Greater
        } else if p1[1] > p2[1] {
          Ordering::Less
        } else if p1[2] < p2[2] {
          Ordering::Greater
        } else if p1[2] > p2[2] {
          Ordering::Less
        } else {
          Ordering::Equal
        }
      } else {
        Ordering::Greater
      }
    } else if p2.is_ok() {
      Ordering::Less
    } else {
      Ordering::Equal
    }
  }

  const INPUTS: &[&str] = &[
    "1.2.3",
    "0.0.0",
    "1.10.0",
    "1.9.12",
    "01.2.3",
    "1.02.003",
    "+1.2.3",
    "1.+2.3",
    "4294967295.0.0",
    "4294967296.0.0",
    "1.2",
    "1.2.3.4",
    "",
    "1..3",
    "1.2.",
    "a.b.c",
    "-1.2.3",
    "1.2.-3",
    " 1.2.3",
    "1.2.3 ",
    "v1.2.3",
    "1.2.3-rc",
    "\u{0661}.2.3"
  ];

  const SIZES: &[Size] = &[Size::Fail, Size::Major, Size::Minor, Size::Patch, Size::None, Size::Empty];

  fn show<T: std::fmt::Debug>(r: Result<T>) -> String {
    match r {
      Ok(v) => format!("Ok({:?})", v),
      Err(e) => format!("Err({:#})", e)
    }
  }

  /// The inputs that the old arithmetic and `Version` both take: the old one also took a `+` sign.
  fn old_valid() -> impl Iterator<Item = &'static &'static str> {
    INPUTS.iter().filter(|i| old_parts(i).is_ok() && !i.contains('+'))
  }

  #[test]
  fn parse_matches_old_parts() {
    for input in INPUTS.iter().filter(|i| !i.contains('+')) {
      let new = Version::parse(input).map(|v| {
        assert_eq!(v.as_str(), *input, "the raw text is kept");
        v.parts
      });
      assert_eq!(show(new), show(old_parts(input)), "parsing {:?}", input);
    }
  }

  #[test]
  fn bump_matches_old_apply() {
    for input in old_valid().filter(|i| !i.starts_with("4294967295")) {
      for size in SIZES {
        let new = Version::parse(input).unwrap().bump(*size).map(Version::into_string);
        assert_eq!(show(new), show(old_apply(*size, input)), "bumping {:?} by {}", input, size);
      }
    }
  }

  #[test]
  fn compare_matches_old_less_than() {
    let valid: Vec<_> = old_valid().collect();
    for a in &valid {
      for b in &valid {
        let new = Version::parse(a).unwrap() < Version::parse(b).unwrap();
        assert_eq!(new, old_less_than(a, b).unwrap(), "{:?} < {:?}", a, b);
      }
    }
  }

  #[test]
  fn sort_matches_old_version_sort() {
    let valid: Vec<_> = old_valid().collect();
    for a in &valid {
      for b in &valid {
        let new = Version::parse(b).unwrap().cmp(&Version::parse(a).unwrap());
        assert_eq!(new, old_version_sort(a, b), "{:?} vs {:?}", a, b);
      }
    }
  }

  #[test]
  fn bump_overflow() {
    let bump =
      |v, size| Version::parse(v).unwrap().bump(size).map(Version::into_string).map_err(|e| format!("{:#}", e));
    assert_eq!(bump("4294967295.0.0", Size::Major), Err("Can't bump the major part of version 4294967295.0.0.".into()));
    assert_eq!(bump("1.4294967295.0", Size::Minor), Err("Can't bump the minor part of version 1.4294967295.0.".into()));
    assert_eq!(bump("1.2.4294967295", Size::Patch), Err("Can't bump the patch part of version 1.2.4294967295.".into()));
    assert_eq!(bump("1.2.4294967295", Size::Minor), Ok("1.3.0".into()));
    assert_eq!(bump("4294967295.0.0", Size::None), Ok("4294967295.0.0".into()));
  }

  /// One rule for every version: three parts of ASCII digits, each within `u32`.
  #[test]
  fn one_version_rule() {
    for input in INPUTS {
      let parsed = Version::parse(input).is_ok();
      assert_eq!(parsed, Mark::new(input.to_string(), 0).validate_version().is_ok(), "{:?}", input);
    }
    for refused in ["+1.2.3", "1.+2.3", "\u{0661}.2.3", "4294967296.0.0"] {
      assert!(Version::parse(refused).is_err(), "{:?}", refused);
    }
    for accepted in ["01.2.3", "4294967295.0.0"] {
      assert!(Version::parse(accepted).is_ok(), "{:?}", accepted);
    }
  }

  #[test]
  fn kept_and_bumped_text() {
    let v = Version::parse("01.2.3").unwrap();
    assert_eq!(v.to_string(), "01.2.3");
    assert_eq!(v, Version::parse("1.2.3").unwrap());
    assert_eq!(v.bump(Size::None).unwrap().as_str(), "1.2.3");
  }
}

//! Versions of the projects, and their arithmetic.

use crate::config::Size;
use crate::errors::{Context as _, Result};
use std::cmp::Ordering;
use std::fmt;

/// A `major.minor.patch` version.
///
/// It keeps the text it was parsed from: a version that isn't bumped is shown and written back as it was read, even
/// when it isn't canonical (`01.2.3` or `+1.2.3`, which `u32` parsing accepts). A bumped version is canonical.
/// Versions compare by their numbers only.
#[derive(Clone, Debug)]
pub struct Version {
  parts: [u32; 3],
  raw: String
}

impl Version {
  pub fn parse(v: &str) -> Result<Version> {
    let parts: Vec<u32> = v
      .split('.')
      .map(|p| p.parse())
      .collect::<std::result::Result<_, _>>()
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

  /// The version that follows this one after changes of the given size: `Size::Fail` has none.
  pub fn bump(&self, size: Size) -> Result<Version> {
    let [major, minor, patch] = self.parts;
    let parts = match size {
      Size::Major => [major + 1, 0, 0],
      Size::Minor => [major, minor + 1, 0],
      Size::Patch => [major, minor, patch + 1],
      Size::None | Size::Empty => self.parts,
      Size::Fail => bail!("Unparseable conventional commit encountered.")
    };
    Ok(Version::from_parts(parts))
  }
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

#[cfg(test)]
mod test {
  use super::Version;
  use crate::config::Size;
  use crate::errors::{Context as _, Result};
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

  #[test]
  fn parse_matches_old_parts() {
    for input in INPUTS {
      let new = Version::parse(input).map(|v| {
        assert_eq!(v.as_str(), *input, "the raw text is kept");
        v.parts
      });
      assert_eq!(show(new), show(old_parts(input)), "parsing {:?}", input);
    }
  }

  #[test]
  fn bump_matches_old_apply() {
    for input in INPUTS.iter().filter(|i| old_parts(i).is_ok() && !i.starts_with("4294967295")) {
      for size in SIZES {
        let new = Version::parse(input).unwrap().bump(*size).map(Version::into_string);
        assert_eq!(show(new), show(old_apply(*size, input)), "bumping {:?} by {}", input, size);
      }
    }
  }

  #[test]
  fn compare_matches_old_less_than() {
    let valid: Vec<_> = INPUTS.iter().filter(|i| old_parts(i).is_ok()).collect();
    for a in &valid {
      for b in &valid {
        let new = Version::parse(a).unwrap() < Version::parse(b).unwrap();
        assert_eq!(new, old_less_than(a, b).unwrap(), "{:?} < {:?}", a, b);
      }
    }
  }

  #[test]
  fn sort_matches_old_version_sort() {
    let valid: Vec<_> = INPUTS.iter().filter(|i| old_parts(i).is_ok()).collect();
    for a in &valid {
      for b in &valid {
        let new = Version::parse(b).unwrap().cmp(&Version::parse(a).unwrap());
        assert_eq!(new, old_version_sort(a, b), "{:?} vs {:?}", a, b);
      }
    }
  }

  #[test]
  fn kept_and_bumped_text() {
    let v = Version::parse("01.2.3").unwrap();
    assert_eq!(v.to_string(), "01.2.3");
    assert_eq!(v, Version::parse("1.2.3").unwrap());
    assert_eq!(v.bump(Size::None).unwrap().as_str(), "1.2.3");
    assert_eq!(Version::parse("+1.2.3").unwrap().bump(Size::Minor).unwrap().as_str(), "1.3.0");
  }
}

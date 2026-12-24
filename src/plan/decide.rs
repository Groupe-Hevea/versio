//! The new version of a project, from the size of its changes and its previous and current versions.

use crate::errors::Result;
use crate::version::{Size, Version};

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
  /// The project wasn't touched: it keeps its current version.
  Unchanged,
  /// Some commits couldn't be sized.
  Fail,
  /// The project had no previous version: its current version is new.
  New,
  /// The current version is behind the bumped previous version: it moves to the target.
  Bump { prev: String, target: Version },
  /// The current version is already at or past the bumped previous version: it stays, and is tagged as released.
  Forward { prev: String, current: Version, target: Version }
}

/// The decision of a project, with the versions it was made from.
pub struct Decided {
  pub prev: Option<String>,
  pub curt: String,
  pub decision: Decision
}

impl Decision {
  /// Whether the project keeps the version of its previous release, for all its changes: such a release has nothing to
  /// add to the changelog, which already has an entry for that version.
  pub fn keeps_version(&self) -> bool {
    match self {
      Decision::Unchanged => true,
      Decision::Forward { prev, current, .. } => Version::parse(prev).is_ok_and(|prev| prev == *current),
      Decision::Fail | Decision::New | Decision::Bump { .. } => false
    }
  }

  /// The version the project is released at, which its major restrictions must allow: none if it isn't released.
  pub fn released(&self, curt: &str) -> Result<Option<Version>> {
    Ok(match self {
      Decision::Bump { target, .. } => Some(target.clone()),
      Decision::Forward { current, .. } => Some(current.clone()),
      Decision::New => Some(Version::parse(curt)?),
      Decision::Unchanged | Decision::Fail => None
    })
  }
}

/// Decides how a project changes. Versions are only parsed when a bump needs them, so that `Unchanged`, `Fail` and
/// `New` projects don't fail on a version that isn't `major.minor.patch`.
pub fn decide(size: Size, prev: Option<&str>, curt: &str) -> Result<Decision> {
  if size == Size::Empty {
    return Ok(Decision::Unchanged);
  }
  if size.is_failure() {
    return Ok(Decision::Fail);
  }
  let Some(prev) = prev else { return Ok(Decision::New) };

  let target = Version::parse(prev)?.bump(size)?;
  let current = Version::parse(curt)?;
  let prev = prev.to_string();
  Ok(if current < target { Decision::Bump { prev, target } } else { Decision::Forward { prev, current, target } })
}

#[cfg(test)]
mod test {
  use super::{Decision, decide};
  use crate::version::Size;
  use crate::version::Version;

  fn v(s: &str) -> Version { Version::parse(s).unwrap() }

  #[test]
  fn decisions() {
    let bump = |p: &str, t| Decision::Bump { prev: p.to_string(), target: v(t) };
    let forward = |p: &str, c, t| Decision::Forward { prev: p.to_string(), current: v(c), target: v(t) };

    let cases = [
      (Size::Empty, Some("1.2.3"), "1.2.3", Decision::Unchanged),
      (Size::Empty, None, "junk", Decision::Unchanged),
      (Size::Empty, Some("junk"), "junk", Decision::Unchanged),
      (Size::Fail, Some("1.2.3"), "1.2.3", Decision::Fail),
      (Size::Fail, Some("junk"), "junk", Decision::Fail),
      (Size::Fail, None, "1.2.3", Decision::Fail),
      (Size::Major, None, "1.2.3", Decision::New),
      (Size::Patch, None, "junk", Decision::New),
      (Size::Major, Some("1.2.3"), "1.2.3", bump("1.2.3", "2.0.0")),
      (Size::Minor, Some("1.2.3"), "1.2.3", bump("1.2.3", "1.3.0")),
      (Size::Patch, Some("1.2.3"), "1.2.3", bump("1.2.3", "1.2.4")),
      (Size::Patch, Some("1.2.3"), "0.9.0", bump("1.2.3", "1.2.4")),
      (Size::Minor, Some("1.2.3"), "1.3.0", forward("1.2.3", "1.3.0", "1.3.0")),
      (Size::Patch, Some("1.2.3"), "2.0.0", forward("1.2.3", "2.0.0", "1.2.4")),
      (Size::None, Some("1.2.3"), "1.2.3", forward("1.2.3", "1.2.3", "1.2.3")),
      (Size::None, Some("01.2.3"), "1.2.3", forward("01.2.3", "1.2.3", "1.2.3"))
    ];

    for (size, prev, curt, expected) in cases {
      assert_eq!(decide(size, prev, curt).unwrap(), expected, "{} from {:?} to {}", size, prev, curt);
    }
  }

  #[test]
  fn keeps_version() {
    let keeps = |size, prev, curt| decide(size, prev, curt).unwrap().keeps_version();
    assert!(keeps(Size::Empty, Some("1.2.3"), "1.2.3"));
    assert!(keeps(Size::None, Some("1.2.3"), "1.2.3"));
    assert!(keeps(Size::None, Some("01.2.3"), "1.2.3"));
    assert!(!keeps(Size::None, Some("1.2.3"), "1.3.0"));
    assert!(!keeps(Size::Minor, Some("1.2.3"), "1.3.0"));
    assert!(!keeps(Size::Patch, Some("1.2.3"), "1.2.3"));
    assert!(!keeps(Size::None, None, "1.2.3"));
  }

  #[test]
  fn forward_keeps_the_current_text() {
    let Decision::Forward { current, target, .. } = decide(Size::None, Some("1.2.3"), "01.2.3").unwrap() else {
      panic!("not a forward")
    };
    assert_eq!((current.as_str(), target.as_str()), ("01.2.3", "1.2.3"));
  }

  #[test]
  fn unparseable_versions() {
    let message = |size, prev, curt| format!("{:#}", decide(size, prev, curt).unwrap_err());
    assert_eq!(message(Size::Patch, Some("1.2"), "1.2.3"), "Not a 3-part version: 1.2");
    assert_eq!(message(Size::Patch, Some("1.2.3"), "x"), "Couldn't split x into parts: invalid digit found in string");
  }
}

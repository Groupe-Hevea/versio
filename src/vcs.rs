//! Simple management of the current VCS level that we're running at.

use crate::errors::Result;
use crate::git::Repo;
use std::cmp::{max, min};
use tracing::debug;

#[derive(PartialEq, PartialOrd, Eq, Ord, Clone, Copy, Debug)]
pub struct VcsState {
  level: VcsLevel,
  ignore_current: bool,
  /// Whether the command commits and tags: only then may it change the local tags and branch to match the remote.
  writes: bool
}

impl VcsState {
  /// For a command that only reads the repository.
  pub fn reading(level: VcsLevel, ignore_current: bool) -> VcsState {
    VcsState { level, ignore_current, writes: false }
  }

  /// For a command that commits and tags, which needs a clean working tree.
  pub fn writing(level: VcsLevel) -> VcsState { VcsState { level, ignore_current: false, writes: true } }

  pub fn level(&self) -> &VcsLevel { &self.level }
  pub fn ignore_current(&self) -> bool { self.ignore_current }
  pub fn writes(&self) -> bool { self.writes }
}

#[derive(Debug)]
pub struct VcsRange {
  min: VcsLevel,
  max: VcsLevel
}

impl VcsRange {
  pub fn new(min: VcsLevel, max: VcsLevel) -> VcsRange { VcsRange { min, max } }
  pub fn full() -> VcsRange { VcsRange { min: VcsLevel::None, max: VcsLevel::Smart } }
  pub fn exact(lvl: VcsLevel) -> VcsRange { VcsRange { min: lvl, max: lvl } }

  pub fn min(&self) -> VcsLevel { self.min }
  pub fn max(&self) -> VcsLevel { self.max }
  pub fn is_empty(&self) -> bool { self.min > self.max }

  pub fn intersect(&self, other: &VcsRange) -> VcsRange {
    VcsRange::new(max(self.min(), other.min()), min(self.max(), other.max()))
  }

  pub fn detect() -> Result<VcsRange> { Ok(VcsRange::new(VcsLevel::None, Repo::detect(".")?)) }

  pub fn detect_and_combine(pref: &VcsRange, reqd: &VcsRange) -> Result<VcsRange> {
    if pref.is_empty() {
      bail!("Preferred VCS {:?} is empty.", pref);
    } else if reqd.is_empty() {
      bail!("Required VCS {:?} is empty.", reqd);
    }

    let i1 = pref.intersect(reqd);
    if i1.is_empty() {
      if pref.min() > reqd.max() {
        bail!("Preferred VCS {:?} greater than required {:?}.", pref, reqd);
      } else {
        bail!("Preferred VCS {:?} less than required {:?}.", pref, reqd);
      }
    }

    let dctd = VcsRange::detect()?;
    let i2 = i1.intersect(&dctd);
    if i2.is_empty() {
      bail!("Couldn't detect {:?} with preferred {:?} required {:?}", dctd, pref, reqd);
    }

    debug!("Combining preferred {:?}, required {:?}, detected {:?} = {:?}", pref, reqd, dctd, i2.max());

    Ok(i2)
  }
}

#[derive(PartialEq, PartialOrd, Eq, Ord, Clone, Copy, Debug)]
pub enum VcsLevel {
  None = 0,
  Local = 1,
  Remote = 2,
  Smart = 3
}

impl VcsLevel {
  pub fn is_local(&self) -> bool { matches!(self, Self::Local) }
}

#[cfg(test)]
mod test {
  use super::{VcsLevel, VcsRange};

  #[test]
  fn empty_ranges_are_reported() {
    let empty = VcsRange::new(VcsLevel::Remote, VcsLevel::Local);
    assert!(empty.is_empty());
    let full = VcsRange::full();
    let err = VcsRange::detect_and_combine(&empty, &full).unwrap_err();
    assert!(err.to_string().contains("Preferred VCS"), "{err}");
    let err = VcsRange::detect_and_combine(&full, &empty).unwrap_err();
    assert!(err.to_string().contains("Required VCS"), "{err}");
  }

  #[test]
  fn preferred_below_required_is_reported() {
    let pref = VcsRange::exact(VcsLevel::None);
    let reqd = VcsRange::new(VcsLevel::Local, VcsLevel::Smart);
    let err = VcsRange::detect_and_combine(&pref, &reqd).unwrap_err();
    assert!(err.to_string().contains("less than required"), "{err}");
  }

  #[test]
  fn ranges_intersect() {
    let a = VcsRange::new(VcsLevel::None, VcsLevel::Remote);
    let b = VcsRange::new(VcsLevel::Local, VcsLevel::Smart);
    let both = a.intersect(&b);
    assert_eq!((both.min(), both.max()), (VcsLevel::Local, VcsLevel::Remote));
    assert!(VcsLevel::Local.is_local() && !VcsLevel::Remote.is_local());
  }

  #[test]
  fn preferred_above_required_is_reported() {
    let pref = VcsRange::exact(VcsLevel::Smart);
    let reqd = VcsRange::new(VcsLevel::None, VcsLevel::Local);
    let err = VcsRange::detect_and_combine(&pref, &reqd).unwrap_err();
    assert!(err.to_string().contains("greater than required"), "{err}");
  }
}

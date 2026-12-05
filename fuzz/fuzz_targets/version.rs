#![no_main]

use libfuzzer_sys::fuzz_target;
use std::cmp::Ordering;
use versio::fuzzing::{Size, Version};

/// A version is read back from its text, and each bump makes it greater.
fn check(input: &str, v: &Version) {
  assert_eq!(v.as_str(), input);
  assert_eq!(&Version::parse(v.as_str()).expect("reparsed"), v);

  let bumped = |size| v.bump(size).ok();
  let [major, minor, patch] = [Size::Major, Size::Minor, Size::Patch].map(bumped);
  for next in [&major, &minor, &patch].into_iter().flatten() {
    assert!(next > v, "{} after {}", next, v);
    assert_eq!(&Version::parse(next.as_str()).expect("bumped reparsed"), next);
    assert_eq!(next.to_string(), format!("{}.{}.{}", next.major(), next.minor(), patch_of(next)));
  }
  if let (Some(major), Some(minor)) = (&major, &minor) {
    assert!(major > minor);
  }
  if let (Some(minor), Some(patch)) = (&minor, &patch) {
    assert!(minor > patch);
  }
  for size in [Size::None, Size::Empty] {
    assert_eq!(&v.bump(size).expect("no bump"), v);
  }
  assert!(v.bump(Size::Fail).is_err());
}

/// The patch part, from the canonical text of a bumped version.
fn patch_of(v: &Version) -> &str { v.as_str().rsplit('.').next().unwrap() }

// Two versions, one per line: each is checked alone, then both are compared.
fuzz_target!(|input: &[u8]| {
  let Ok(input) = std::str::from_utf8(input) else { return };
  let (a, b) = input.split_once('\n').unwrap_or((input, "0.0.0"));
  let (Ok(va), vb) = (Version::parse(a), Version::parse(b)) else { return };
  check(a, &va);
  let Ok(vb) = vb else { return };
  check(b, &vb);

  let order = va.cmp(&vb);
  assert_eq!(vb.cmp(&va), order.reverse());
  assert_eq!(va.partial_cmp(&vb), Some(order));
  assert_eq!(va == vb, order == Ordering::Equal);
  assert_eq!(
    order,
    (va.major(), va.minor()).cmp(&(vb.major(), vb.minor())).then_with(|| {
      patch_of(&va.bump(Size::None).unwrap())
        .parse::<u32>()
        .unwrap()
        .cmp(&patch_of(&vb.bump(Size::None).unwrap()).parse().unwrap())
    })
  );
});

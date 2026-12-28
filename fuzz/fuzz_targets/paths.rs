#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::{covers, normalized};

// The root of a project, a file and an include pattern, one per line: a path is written as git writes it, whatever its
// form in the config, and a project covers the files under its root, whose special characters stand for themselves.
fuzz_target!(|input: &[u8]| {
  let Ok(input) = std::str::from_utf8(input) else { return };
  let mut lines = input.splitn(3, '\n');
  let mut next = || lines.next().unwrap_or_default();
  let (root, file, pattern) = (next(), next(), next());

  for path in [root, file, pattern] {
    let once = normalized(path);
    assert_eq!(normalized(&once), once);
    assert!(!once.split('/').any(|part| part == "."), "{:?}", once);
    assert_eq!(normalized(&format!("./{}/", path.trim_start_matches('/'))), normalized(path.trim_start_matches('/')));
  }

  // The glob crate backtracks: its time is the length of the path to the power of the number of `*`, so a few of them
  // take minutes on a long path. The patterns come from the user's own config: this only bounds the time here.
  let wildcards = pattern.split(|c| c != '*').filter(|stars| !stars.is_empty()).count();
  if wildcards <= 3 && root.len() + file.len() <= 256 {
    let _ = covers(root, pattern, file);
  }

  // `..` and absolute paths may lead out of the root, and a backslash is a separator on some platforms.
  let plain = |path: &str| !path.starts_with('/') && !path.contains('\\') && !path.split('/').any(|part| part == "..");
  if plain(root) && plain(file) && !normalized(file).is_empty() {
    let path = normalized(format!("{}/{}", root, file).trim_start_matches('/'));
    assert_eq!(covers(root, "**/*", &path), Some(true), "{:?} in {:?}", path, root);
  }
});

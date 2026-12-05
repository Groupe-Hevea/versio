#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::commit_kind;

// The type of a conventional commit is on its first line, before the colon.
fuzz_target!(|input: &[u8]| {
  let Ok(message) = std::str::from_utf8(input) else { return };
  let kind = commit_kind(message);
  assert!(!kind.contains(['\n', ':']), "{:?}", kind);
  if kind != "-" && kind != "!" {
    assert!(message.contains(':'));
  }
});

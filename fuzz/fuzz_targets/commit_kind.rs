#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::commit_kind;

// The type of a conventional commit is on its first line, before the colon, whatever the line endings.
fuzz_target!(|input: &[u8]| {
  let Ok(message) = std::str::from_utf8(input) else { return };
  let kind = commit_kind(message);
  assert!(!kind.contains(['\n', ':']), "{:?}", kind);
  // The messages of `git revert` have no colon of their own.
  if kind != "-" && kind != "!" && kind != "revert" {
    assert!(message.contains(':'));
  }
  if !message.contains('\r') {
    assert_eq!(commit_kind(&message.replace('\n', "\r\n")), kind);
  }
});

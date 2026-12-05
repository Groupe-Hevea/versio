#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::{PrevTagMessage, prev_annotation};

// The annotation of the previous release tag: what it holds is read back the same once written.
fuzz_target!(|input: &[u8]| {
  let Ok(anno) = std::str::from_utf8(input) else { return };
  let Ok(versions) = prev_annotation(anno) else { return };
  let written = serde_json::to_string(&PrevTagMessage::new(versions.clone())).expect("written");
  assert_eq!(prev_annotation(&written).expect("read back"), versions);
});

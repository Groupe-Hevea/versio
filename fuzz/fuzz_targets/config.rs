#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::read_config;

// A `.versio.yaml`: read or refused, never a panic.
fuzz_target!(|input: &[u8]| {
  if let Ok(config) = std::str::from_utf8(input) {
    let _ = read_config(config);
  }
});

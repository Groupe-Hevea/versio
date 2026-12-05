#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::Format;
use versio_fuzz::check_scanner;

fuzz_target!(|input: &[u8]| check_scanner(Format::Toml, input));

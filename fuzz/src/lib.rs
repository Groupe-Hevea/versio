//! The invariants shared by the scanner targets.

use versio::fuzzing::{Format, Found, find, find_version, rewrite};

/// What a release writes in place of the value it found.
const NEW_VALUE: &str = "10.20.30";

/// The input is a path, a newline, then the content of a file. When the scanner of `format` finds a value at the
/// path, a release replaces exactly the bytes of the value, and when it is a version, the file it writes has the new
/// value at the same place. A release may refuse to, if the value isn't written as it reads (escaped, or folded from
/// several lines), but not when its bytes are the value and replacing them gives that file.
pub fn check_scanner(format: Format, input: &[u8]) {
  let Ok(input) = std::str::from_utf8(input) else { return };
  let Some((path, data)) = input.split_once('\n') else { return };

  let found = find(format, path, data);
  let version = find_version(format, path, data);
  match (&found, &version) {
    (Ok(found), Ok(version)) => assert_eq!(found, version),
    (Err(_), Ok(version)) => panic!("only a version is found: {:?}", version),
    _ => ()
  }
  let Ok(Found { value, start }) = found else { return };

  // The bytes of the value are the value, and no escape follows them, which the value would end in.
  let end = start + value.len();
  let written_as_read = data.get(start .. end) == Some(value.as_str()) && !data[end ..].starts_with('\\');
  let replaced = data.get(.. start).zip(data.get(end ..)).map(|(before, after)| {
    let replaced = format!("{}{}{}", before, NEW_VALUE, after);
    let read_back = find(format, path, &replaced).is_ok_and(|f| f == Found { value: NEW_VALUE.into(), start });
    (replaced, read_back)
  });
  match rewrite(format, path, data, NEW_VALUE) {
    Ok(rewritten) => {
      let (replaced, read_back) = replaced.expect("the value's bytes are replaced");
      assert_eq!(rewritten, replaced);
      // A value that isn't a version may end with a line break that the format adds back (a YAML block).
      assert!(read_back || version.is_err(), "the new version isn't read back");
    }
    Err(e) => assert!(!(written_as_read && replaced.is_some_and(|(_, read_back)| read_back)), "refused: {:#}", e)
  }
}

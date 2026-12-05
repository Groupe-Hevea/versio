#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::{Commit, Size, render_changelog};

// A pull request's title, a commit's summary and URL, then its message, one per line: the builtin templates render
// whatever text they hold.
fuzz_target!(|input: &[u8]| {
  let Ok(input) = std::str::from_utf8(input) else { return };
  let mut lines = input.splitn(4, '\n');
  let mut next = || lines.next().unwrap_or_default().to_string();
  let (title, summary, url, message) = (next(), next(), next(), next());
  let url = Some(url).filter(|u| !u.is_empty());
  for builtin in ["html", "json"] {
    let commits =
      vec![Commit { summary: summary.clone(), message: message.clone(), url: url.clone(), size: Size::Minor }];
    render_changelog(builtin, 7, title.clone(), url.clone(), commits, message.clone()).expect("rendered");
  }
});

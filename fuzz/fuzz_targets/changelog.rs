#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::{Commit, Size, old_content, render_changelog};

/// The changelog of a pull request with one commit, as a builtin template renders it.
fn render(builtin: &str, title: &str, summary: &str, url: &Option<String>, message: &str, old_content: &str) -> String {
  let commits = vec![Commit { summary: summary.into(), message: message.into(), url: url.clone(), size: Size::Minor }];
  render_changelog(builtin, 7, title.into(), url.clone(), commits, old_content.into()).expect("rendered")
}

// A pull request's title, a commit's summary and URL, then its message, one per line: the builtin templates render
// whatever text they hold. The JSON one makes a document that holds them as they are; the HTML one escapes them, so
// that they add no markup.
fuzz_target!(|input: &[u8]| {
  let Ok(input) = std::str::from_utf8(input) else { return };
  let mut lines = input.splitn(4, '\n');
  let mut next = || lines.next().unwrap_or_default().to_string();
  let (title, summary, url, message) = (next(), next(), next(), next());
  let url = Some(url).filter(|u| !u.is_empty());

  let json = render("json", &title, &summary, &url, &message, &message);
  let doc: serde_json::Value = serde_json::from_str(&json).expect("the JSON changelog is JSON");
  let pr = &doc["release"]["prs"][0];
  assert_eq!(pr["title"], title.as_str());
  assert_eq!(pr["commits"][0]["summary"], summary.as_str());
  assert_eq!(pr["commits"][0]["message"], message.trim());
  assert_eq!(pr["commits"][0]["href"], url.as_deref().unwrap_or_default());

  let html = render("html", &title, &summary, &url, &message, "");
  let plain_url = url.as_ref().map(|_| "u".to_string());
  let plain = render("html", "t", "s", &plain_url, "m", "");
  assert_eq!(html.matches('<').count(), plain.matches('<').count(), "the texts add markup");

  // The next release keeps all of this one, even if its texts hold the markers of the content.
  let next = render("html", "t", "s", &None, "m", &old_content(&html));
  let (kept, next) = (old_content(&html), old_content(&next));
  assert!(next.contains(&kept) && kept.contains("class=\"release\""), "content is lost");
});

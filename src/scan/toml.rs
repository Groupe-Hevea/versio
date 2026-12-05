//! Utilities to find a mark in a TOML file.

use crate::errors::Result;
use crate::mark::Mark;
use crate::scan::Scanner;
use crate::scan::nth::NthElement;
use crate::scan::parts::{Part, parse_path};
use serde::de::DeserializeSeed;
use toml::Spanned;

#[derive(Clone, Debug)]
pub struct TomlScanner {
  target: Vec<Part>
}

impl TomlScanner {
  pub fn build(parts: Vec<Part>) -> TomlScanner { TomlScanner { target: parts } }

  pub fn new(target: &str) -> TomlScanner { TomlScanner { target: parse_path(target) } }
}

impl Scanner for TomlScanner {
  fn find(&self, data: &str) -> Result<Mark> { scan_toml(data, &self.target) }
}

fn scan_toml(data: &str, parts: &[Part]) -> Result<Mark> {
  let value: Spanned<String> = NthElement::new(parts).deserialize(toml::Deserializer::parse(data)?)?;
  let index = content_start(data, value.span().start);

  Ok(Mark::new(value.into_inner(), index))
}

/// Where the content of the string written at `at` starts: after its quote, or after the three quotes of a multi-line
/// string and the newline that TOML drops when it follows them.
fn content_start(data: &str, at: usize) -> usize {
  let token = data.get(at ..).unwrap_or_default();
  if !(token.starts_with("\"\"\"") || token.starts_with("'''")) {
    return at + 1;
  }
  let content = &token[3 ..];
  let newline = ["\n", "\r\n"].into_iter().find(|nl| content.starts_with(nl)).map_or(0, str::len);
  at + 3 + newline
}

#[cfg(test)]
mod test {
  use super::TomlScanner;
  use crate::scan::Scanner;
  use crate::scan::parts::Part;

  #[test]
  fn test_toml() {
    let doc = r#"
version = "1.2.3""#;

    let mark = TomlScanner::new("version").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(12, mark.start());
  }

  #[test]
  fn test_toml_seq() {
    let doc = r#"
thing = [ "thing2", "1.2.3" ]"#;

    let mark = TomlScanner::new("thing.1").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(22, mark.start());
  }

  #[test]
  fn test_toml_complex() {
    let doc = r#"
[version]
"thing" = [ "2.4.6", { "version" = "1.2.3" } ]"#;

    let mark = TomlScanner::new("version.thing.1.version").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(47, mark.start());
  }

  #[test]
  fn test_toml_clever() {
    let doc = r#"
[[0]]
"the.version" = "1.2.3""#;

    let mark =
      TomlScanner::build(vec![Part::Map("0".into()), Part::Seq(0), Part::Map("the.version".into())]).find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(24, mark.start());
  }

  /// The content of a multi-line string starts after its three quotes, and after the newline that TOML drops when it
  /// follows them.
  #[test]
  fn test_toml_multi_line_strings() {
    let docs = [
      "version = \"\"\"1.2.3\"\"\"",
      "version = '''1.2.3'''",
      "version = \"\"\"\n1.2.3\"\"\"",
      "version = '''\r\n1.2.3'''",
      "version = '1.2.3'"
    ];
    for doc in docs {
      let mark = TomlScanner::new("version").find(doc).unwrap();
      assert_eq!(mark.value(), "1.2.3");
      assert_eq!(mark.start(), doc.find("1.2.3").unwrap(), "{:?}", doc);
    }
  }

  #[test]
  fn test_toml_utf8() {
    let doc = r#"
"thíng" = [ "thíng2", "1.2.3" ]"#;

    let mark = TomlScanner::new("thíng.1").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(26, mark.start());
  }
}

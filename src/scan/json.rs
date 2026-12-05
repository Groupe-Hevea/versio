//! Utilities to find a mark in a JSON file.

use crate::errors::Result;
use crate::mark::Mark;
use crate::scan::Scanner;
use crate::scan::nth::NthElement;
use crate::scan::parts::{Part, parse_path};
use serde::de::DeserializeSeed;
use serde_json::value::RawValue;

#[derive(Clone, Debug)]
pub struct JsonScanner {
  target: Vec<Part>
}

impl JsonScanner {
  pub fn build(parts: Vec<Part>) -> JsonScanner { JsonScanner { target: parts } }

  pub fn new(target: &str) -> JsonScanner { JsonScanner { target: parse_path(target) } }
}

impl Scanner for JsonScanner {
  fn find(&self, data: &str) -> Result<Mark> { scan_json(data, &self.target) }
}

fn scan_json(data: &str, parts: &[Part]) -> Result<Mark> {
  let mut deserializer = serde_json::Deserializer::from_str(data);
  let raw: &RawValue = NthElement::new(parts).deserialize(&mut deserializer)?;
  // Only whitespace may follow the document.
  deserializer.end()?;
  let value: String = serde_json::from_str(raw.get())?;

  // The raw value is a slice of `data`: the string is written between its quotes.
  let index = raw.get().as_ptr() as usize - data.as_ptr() as usize + 1;
  Ok(Mark::written(value, index, raw.get().len() - 2))
}

#[cfg(test)]
mod test {
  use super::JsonScanner;
  use crate::scan::Scanner;
  use crate::scan::parts::Part;

  #[test]
  fn test_json() {
    let doc = r#"
{
  "version": "1.2.3"
}"#;

    let mark = JsonScanner::new("version").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(17, mark.start());
  }

  #[test]
  fn test_json_seq() {
    let doc = r#"
[
  "thing",
  [
    "thing2",
    "1.2.3"
  ]
]"#;

    let mark = JsonScanner::new("1.1").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(37, mark.start());
  }

  #[test]
  fn test_json_complex() {
    let doc = r#"
{
  "version": {
    "thing": [
      "2.4.6",
      { "version": "1.2.3" }
    ]
  }
}"#;

    let mark = JsonScanner::new("version.thing.1.version").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(68, mark.start());
  }

  #[test]
  fn test_json_clever() {
    let doc = r#"
{
  "outer": {
    "0": [
      { "the.version": "1.2.3" }
    ]
  }
}"#;

    let mark = JsonScanner::build(vec![
      Part::Map("outer".into()),
      Part::Map("0".into()),
      Part::Seq(0),
      Part::Map("the.version".into()),
    ])
    .find(doc)
    .unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(51, mark.start());
  }

  #[test]
  fn test_json_spacing_and_escapes() {
    let doc = r#"{"a\"b": "x\ny", "version" :
  "1.2.3" }"#;

    let mark = JsonScanner::new("version").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(doc.find("1.2.3").unwrap(), mark.start());
  }

  #[test]
  fn test_json_non_string_values_are_errors() {
    for value in ["1", "1.5", "-2", "true", "null", "[\"1.2.3\"]", "{\"v\": \"1.2.3\"}"] {
      let doc = format!("{{\"version\": {}}}", value);
      assert!(JsonScanner::new("version").find(&doc).is_err(), "{}", doc);
      let doc = format!("[{}]", value);
      assert!(JsonScanner::new("0").find(&doc).is_err(), "{}", doc);
    }
    let err = JsonScanner::new("version").find(r#"{"version": 1}"#).unwrap_err();
    assert!(err.to_string().contains("expected a string"), "{}", err);
  }

  /// A file is one JSON document: anything but whitespace after it is an error, as when reading it whole.
  #[test]
  fn test_json_trailing_content_is_an_error() {
    assert_eq!(JsonScanner::new("version").find("{\"version\": \"1.2.3\"}\n \t\n").unwrap().value(), "1.2.3");
    for doc in [r#"{"version": "1.2.3"} x"#, r#"{"version": "1.2.3"}}"#, r#"{"version": "1.2.3"}{}"#, r#"["1.2.3"] 1"#]
    {
      let path = if doc.starts_with('[') { "0" } else { "version" };
      assert!(JsonScanner::new(path).find(doc).is_err(), "{}", doc);
    }
  }

  #[test]
  fn test_json_utf8() {
    let doc = r#"
[
  "thíng",
  [
    "thíng2",
    "1.2.3"
  ]
]"#;

    let mark = JsonScanner::new("1.1").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(39, mark.start());
  }
}

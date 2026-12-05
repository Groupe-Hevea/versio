//! Utilities to find a mark in a XML file.

use crate::errors::Result;
use crate::mark::Mark;
use crate::scan::Scanner;
use crate::scan::parts::{Part, is_match_str, parse_path};
use xmlparser::{ElementEnd, Token, Tokenizer};

#[derive(Clone, Debug)]
pub struct XmlScanner {
  target: Vec<Part>
}

impl XmlScanner {
  pub fn build(parts: Vec<Part>) -> XmlScanner { XmlScanner { target: parts } }

  pub fn new(target: &str) -> XmlScanner { XmlScanner { target: parse_path(target) } }
}

impl Scanner for XmlScanner {
  fn find(&self, data: &str) -> Result<Mark> { scan_xml(data, &self.target) }
}

fn scan_xml(data: &str, target: &[Part]) -> Result<Mark> {
  // The parts still expected, the next one first.
  let mut parts = target;

  if parts.is_empty() {
    bail!("No parts found for XML spec");
  }

  let mut extra_depth = 0;
  let mut on_target = false;

  for token in Tokenizer::from(data) {
    match token? {
      Token::ElementStart { local, .. } => {
        if extra_depth == 0 && is_match_str(local.as_str(), parts.first()) {
          parts = &parts[1 ..];
          if parts.is_empty() {
            on_target = true;
          }
        } else {
          extra_depth += 1;
        }
      }
      Token::ElementEnd { end, .. } if is_ending(&end) => {
        if extra_depth > 0 {
          extra_depth -= 1;
        } else {
          bail!("Couldn't find version in XML: still expecting {:?}", reversed(parts));
        }
      }
      // The text of an element inside the target isn't the target's.
      Token::Text { text } if on_target && extra_depth == 0 => {
        return Ok(Mark::new(text.as_str().into(), text.start()));
      }
      _ => ()
    }
  }

  bail!("Couldn't find version at end of XML: still expecting {:?}", reversed(parts))
}

/// The parts still expected, as the errors have always listed them: the next one last.
fn reversed(parts: &[Part]) -> Vec<&Part> { parts.iter().rev().collect() }

fn is_ending(end: &ElementEnd) -> bool { matches!(end, ElementEnd::Close(..) | ElementEnd::Empty) }

#[cfg(test)]
mod test {
  use super::XmlScanner;
  use crate::scan::Scanner;
  use crate::scan::parts::Part;

  #[test]
  fn test_xml() {
    let doc = r#"
<version>1.2.3</version>"#;

    let mark = XmlScanner::new("version").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(10, mark.start());
  }

  #[test]
  fn test_xml_complex() {
    let doc = r#"
<version>
  <thing>
    <version>1.2.3</version>
  </thing>
</version>"#;

    let mark = XmlScanner::new("version.thing.version").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(34, mark.start());
  }

  #[test]
  fn test_xml_clever() {
    let doc = r#"
<_0>
  <the.version>1.2.3</version>
</_0>"#;

    let mark = XmlScanner::build(vec![Part::Map("_0".into()), Part::Map("the.version".into())]).find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(21, mark.start());
  }

  /// The text of the target is its own, not the one of an element inside it.
  #[test]
  fn test_xml_text_of_a_child_is_not_the_value() {
    let doc = "<project><version><x>9.9.9</x>1.2.3</version></project>";
    let mark = XmlScanner::new("project.version").find(doc).unwrap();
    assert_eq!((mark.value(), mark.start()), ("1.2.3", 30));

    assert!(XmlScanner::new("project.version").find("<project><version><x>9.9.9</x></version></project>").is_err());
  }

  #[test]
  fn test_xml_utf8() {
    let doc = r#"
<naïve><versíøn>1.2.3</naïve></versíøn>"#;

    let mark = XmlScanner::new("naïve.versíøn").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(20, mark.start());
  }
}

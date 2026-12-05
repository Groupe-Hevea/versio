//! Utilities to find a mark in a YAML file.

use crate::errors::{Error, Result};
use crate::mark::{CharMark, Mark};
use crate::scan::Scanner;
#[cfg(test)]
use crate::scan::parts::ToPart;
use crate::scan::parts::{IntoPartVec, Part};
use serde_saphyr::granit_parser::{Event, Parser, ScalarStyle, Span, TrySpannedEventReceiver};

#[derive(Clone, Debug)]
pub struct YamlScanner {
  target: Vec<Part>
}

impl YamlScanner {
  pub fn build(parts: Vec<Part>) -> YamlScanner { YamlScanner { target: parts } }

  #[cfg(test)]
  pub fn new(target: &str) -> YamlScanner { YamlScanner { target: target.into_part_vec() } }

  #[cfg(test)]
  pub fn from_parts(target: &[&dyn ToPart]) -> YamlScanner { YamlScanner { target: target.into_part_vec() } }
}

impl Scanner for YamlScanner {
  fn find(&self, data: &str) -> Result<Mark> {
    let char_mark = scan_yaml(data, self.target.clone())?;
    char_mark.into_byte_mark(data)
  }
}

fn scan_yaml<P: IntoPartVec>(data: &str, loc: P) -> Result<CharMark> {
  let mut rcvr = Receiver::new(loc.into_part_vec());
  let mut parser = Parser::new_from_str(data);
  match parser.try_load(&mut rcvr, false) {
    Ok(()) => (),
    // Stopping early is how the receiver reports what it found, or a mismatch between the file and the path.
    Err(e) => match rcvr.error.take() {
      Some(error) => return Err(error),
      None if rcvr.result.is_some() => (),
      None => bail!("Unable to parse YAML: {:?}", e)
    }
  }
  rcvr.result.ok_or_else(|| bad!("No value found in YAML at {:?}.", rcvr.parts))
}

/// Marks the early stop of a scan: either the value was found, or the error is in `Receiver::error`.
#[derive(Debug)]
struct Stop;

struct Receiver {
  parts: Vec<Part>,
  stack: Vec<Loc>,
  depth: usize,
  result: Option<CharMark>,
  error: Option<Error>
}

impl Receiver {
  pub fn new(parts: Vec<Part>) -> Receiver {
    Receiver { parts, stack: Vec::new(), depth: 0, result: None, error: None }
  }

  fn found_key(&mut self) { self.depth += 1; }

  fn before_object(&mut self) {
    if let (Some(Loc::Seq(i)), Some(Part::Seq(target))) = (self.stack.last(), self.parts.get(self.depth))
      && self.stack.len() == self.depth + 1
      && target == i
    {
      self.depth += 1;
    }
  }

  fn after_object(&mut self, unnest: bool) -> Result<()> {
    if unnest && self.stack.len() == self.depth {
      bail!("No value found in YAML at {:?}: the containing sequence or map ended.", self.parts);
    }

    match self.stack.last_mut() {
      Some(Loc::Map(val)) => *val = !*val,
      Some(Loc::Seq(i)) => *i += 1,
      None => ()
    }
    Ok(())
  }

  fn expecting(&self) -> Result<Expect> {
    let expect = if self.stack.len() < self.depth {
      bail!("YAML ended its nesting before reaching {:?}.", self.parts);
    } else if self.stack.len() == self.depth {
      match self.parts.get(self.depth) {
        None => Expect::Scalar,
        Some(Part::Map(_)) => Expect::Map,
        Some(Part::Seq(_)) => Expect::Seq
      }
    } else if self.stack.len() == self.depth + 1 {
      match (self.parts.get(self.depth), self.stack.last()) {
        (Some(Part::Map(key)), Some(Loc::Map(false))) => Expect::Key(key.clone()),
        _ => Expect::None
      }
    } else {
      Expect::None
    };
    Ok(expect)
  }

  fn handle(&mut self, ev: Event, span: Span) -> Result<()> {
    match ev {
      Event::MappingStart(..) => {
        self.before_object();
        match self.expecting()? {
          Expect::Map | Expect::None => (),
          other => bail!("Found a map in YAML where {} was expected, looking for {:?}.", other, self.parts)
        }
        self.stack.push(Loc::Map(false));
      }
      Event::SequenceStart(..) => {
        self.before_object();
        match self.expecting()? {
          Expect::Seq | Expect::None => (),
          other => bail!("Found a sequence in YAML where {} was expected, looking for {:?}.", other, self.parts)
        }
        self.stack.push(Loc::Seq(0));
      }
      Event::MappingEnd | Event::SequenceEnd => {
        self.stack.pop();
        self.after_object(true)?;
      }
      Event::Scalar(val, style, ..) => {
        self.before_object();
        match self.expecting()? {
          Expect::Scalar => {
            let mut index = span.start.index();
            if matches!(style, ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted) {
              index += 1;
            }
            self.result = Some(CharMark::new(val.into_owned(), index));
          }
          Expect::Key(key) => {
            if val == key {
              self.found_key();
            }
          }
          Expect::None => (),
          other => bail!("Found value \"{}\" in YAML where {} was expected, looking for {:?}.", val, other, self.parts)
        }
        self.after_object(false)?;
      }
      _ => ()
    }
    Ok(())
  }
}

impl<'input> TrySpannedEventReceiver<'input> for Receiver {
  type Error = Stop;

  fn on_event(&mut self, ev: Event<'input>, span: Span) -> std::result::Result<(), Stop> {
    if let Err(e) = self.handle(ev, span) {
      self.error = Some(e);
    }
    if self.result.is_some() || self.error.is_some() { Err(Stop) } else { Ok(()) }
  }
}

#[derive(Debug)]
enum Loc {
  Map(bool),
  Seq(usize)
}

#[derive(Debug)]
enum Expect {
  Map,
  Seq,
  Scalar,
  Key(String),
  None
}

impl std::fmt::Display for Expect {
  fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
    match self {
      Expect::Map => write!(f, "a map"),
      Expect::Seq => write!(f, "a sequence"),
      Expect::Scalar => write!(f, "a value"),
      Expect::Key(key) => write!(f, "key \"{}\"", key),
      Expect::None => write!(f, "nothing")
    }
  }
}

#[cfg(test)]
mod test {
  use super::{YamlScanner, scan_yaml};
  use crate::scan::Scanner;

  #[test]
  fn test_yaml() {
    let doc = r#"version: 1.2.3"#;

    let char_mark = scan_yaml(doc, "version").unwrap();
    assert_eq!("1.2.3", char_mark.value());
    assert_eq!(9, char_mark.char_start());
  }

  #[test]
  fn test_long_yaml() {
    let doc = r#"
name: "Bob"
thing:
  - first
  - second: 1
  - third: |
      yo
      ho
  - fourth: >
      hey
      yo
    other_x: '2.4.6'
  - hmmm
  - version: 1.2.3
  - this is long"#;

    let char_mark = scan_yaml(doc, "thing.3.other_x").unwrap();
    assert_eq!("2.4.6", char_mark.value());
    assert_eq!(122, char_mark.char_start());
  }

  #[test]
  fn test_yaml_load_utf8() {
    let doc = r#"
name: "Bób"
thing:
  - versîøn: 1.2.3"#;

    let mark = YamlScanner::new("thing.0.versîøn").find(doc).unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(36, mark.start());
  }

  #[test]
  fn test_yaml_basic() {
    let doc = r#"
package:
  - version: "0.0.6""#;

    let mark = YamlScanner::new("package.0.version").find(doc).unwrap();
    assert_eq!("0.0.6", mark.value());
    assert_eq!(24, mark.start());
  }

  #[test]
  fn test_yaml_clever() {
    let doc = r#"
package:
  0: { the.version: "0.0.6" }"#;

    // "package.0.the.version" doesn't work here.
    let mark = YamlScanner::from_parts(&[&"package", &"0", &"the.version"]).find(doc).unwrap();
    assert_eq!("0.0.6", mark.value());
    assert_eq!(31, mark.start());
  }

  #[test]
  fn test_yaml_missing_key_is_an_error() {
    let err = YamlScanner::new("package.version").find("package:\n  name: x\n").unwrap_err();
    assert!(err.to_string().contains("No value found"), "{}", err);
  }

  #[test]
  fn test_yaml_empty_value_is_not_a_version() {
    for doc in ["version:\nname: x\n", "version:"] {
      assert!(YamlScanner::new("version").find_version(doc).is_err(), "{:?}", doc);
    }
  }

  // An empty value that starts exactly where the file ends panics in `CharMark::into_byte_mark`: see B4 in the
  // restructuring plan, which turns it into an error.
  #[test]
  #[ignore = "panics until B4"]
  fn test_yaml_empty_value_at_the_end_of_the_file() {
    assert!(YamlScanner::new("1").find_version("- 1.2.3\n-").is_err());
  }

  #[test]
  fn test_yaml_shape_mismatch_is_an_error() {
    // The path expects a sequence where the file has a map: this used to panic.
    let err = YamlScanner::new("package.0").find("package:\n  name: x\n").unwrap_err();
    assert!(err.to_string().contains("map"), "{}", err);
  }
}

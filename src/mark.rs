//! Management of reading and writing marks to files.

use crate::errors::Result;
#[cfg(test)]
use crate::scan::find_reg_data;
use crate::scan::{JsonScanner, Scanner, TomlScanner, XmlScanner, YamlScanner, find_regex};
use crate::version::Version;
use regex::Regex;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub enum Picker {
  Json(JsonScanner),
  Yaml(YamlScanner),
  Toml(TomlScanner),
  Xml(XmlScanner),
  Line(LinePicker),
  File(FilePicker)
}

impl Picker {
  #[cfg(test)]
  pub fn picker_type(&self) -> &'static str {
    match self {
      Picker::Json(_) => "json",
      Picker::Yaml(_) => "yaml",
      Picker::Toml(_) => "toml",
      Picker::Xml(_) => "xml",
      Picker::Line(_) => "line",
      Picker::File(_) => "file"
    }
  }

  fn scanner(&self) -> &dyn Scanner {
    match self {
      Picker::Json(p) => p,
      Picker::Yaml(p) => p,
      Picker::Toml(p) => p,
      Picker::Xml(p) => p,
      Picker::Line(p) => p,
      Picker::File(p) => p
    }
  }

  pub fn scan(&self, data: NamedData) -> Result<MarkedData> { self.scanner().scan(data) }

  pub fn find(&self, data: &str) -> Result<Mark> { self.scanner().find_version(data) }
}

/// A version found by a regex pattern, compiled when the config is read: its first capture group is the version.
#[derive(Clone)]
pub struct LinePicker {
  pattern: Regex
}

impl LinePicker {
  pub fn new(pattern: &str) -> Result<LinePicker> {
    // The error shows the pattern over several lines: its last one says what's wrong.
    let pattern = Regex::new(pattern).map_err(|e| {
      let message = e.to_string();
      let why = message.lines().last().unwrap_or_default().trim_start_matches("error: ").to_string();
      bad!("invalid pattern {:?}: {}", pattern, why)
    })?;
    if pattern.captures_len() < 2 {
      bail!("pattern {:?} has no capture group for the version", pattern.as_str());
    }
    Ok(LinePicker { pattern })
  }
}

/// As the pattern was written.
impl std::fmt::Debug for LinePicker {
  fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
    f.debug_struct("LinePicker").field("pattern", &self.pattern.as_str()).finish()
  }
}

impl Scanner for LinePicker {
  fn find(&self, data: &str) -> Result<Mark> { find_regex(data, &self.pattern) }
}

#[derive(Clone, Debug)]
pub struct FilePicker {}

impl Scanner for FilePicker {
  fn find(&self, data: &str) -> Result<Mark> { Ok(Mark::new(data.trim_end().to_string(), 0)) }
}

pub struct NamedData {
  writeable_path: PathBuf,
  data: String
}

impl From<NamedData> for String {
  fn from(d: NamedData) -> String { d.data }
}

impl NamedData {
  pub fn new(writeable_path: PathBuf, data: String) -> NamedData { NamedData { writeable_path, data } }
  pub fn writeable_path(&self) -> &Path { &self.writeable_path }
  pub fn data(&self) -> &str { &self.data }
  pub fn mark(self, mark: Mark) -> MarkedData { MarkedData::new(self.writeable_path, self.data, mark) }
}

pub struct MarkedData {
  writeable_path: PathBuf,
  data: String,
  mark: Mark
}

impl MarkedData {
  pub fn new(writeable_path: PathBuf, data: String, mark: Mark) -> MarkedData {
    MarkedData { writeable_path, data, mark }
  }

  pub fn value(&self) -> &str { self.mark.value() }
  pub fn start(&self) -> usize { self.mark.start() }

  pub fn write_new_value(&mut self, new_val: &str) -> Result<()> {
    self.set_value(new_val)?;
    self.write()?;
    Ok(())
  }

  /// Replaces the value in the data, where it was found: only if it is written there as it was read, not escaped nor
  /// folded from several lines.
  fn set_value(&mut self, new_val: &str) -> Result<()> {
    let st = self.start();
    let ed = st + self.value().len();
    if self.data.get(st .. ed) != Some(self.value()) {
      bail!(
        "Can't write {} in {}: the value \"{}\" isn't written as is there, but escaped or over several lines.",
        new_val,
        self.writeable_path.to_string_lossy(),
        self.value()
      );
    }
    self.data.replace_range(st .. ed, new_val);
    self.mark.set_value(new_val.to_string());
    Ok(())
  }

  fn write(&self) -> Result<()> { Ok(std::fs::write(&self.writeable_path, &self.data)?) }
}

#[derive(Debug)]
pub struct Mark {
  value: String,
  byte_start: usize
}

impl Mark {
  pub fn new(value: String, byte_start: usize) -> Mark { Mark { value, byte_start } }

  pub fn validate_version(&self) -> Result<()> {
    Version::parse(&self.value).map_err(|_| bad!("Value \"{}\" is not a version.", self.value))?;
    Ok(())
  }

  pub fn value(&self) -> &str { &self.value }
  pub fn set_value(&mut self, new_val: String) { self.value = new_val; }
  pub fn start(&self) -> usize { self.byte_start }
  pub fn into_value(self) -> String { self.value }
}

#[derive(Debug)]
pub struct CharMark {
  value: String,
  char_start: usize
}

impl CharMark {
  pub fn new(value: String, char_start: usize) -> CharMark { CharMark { value, char_start } }

  #[cfg(test)]
  pub fn value(&self) -> &str { &self.value }

  #[cfg(test)]
  pub fn char_start(&self) -> usize { self.char_start }

  /// The mark with its position in bytes: it may start at the very end of `data`, as an empty value there does.
  pub fn into_byte_mark(self, data: &str) -> Result<Mark> {
    let start = match data.char_indices().nth(self.char_start) {
      Some((start, _)) => start,
      None if self.char_start == data.chars().count() => data.len(),
      None => bail!("Value \"{}\" starts past the end of the file.", self.value)
    };
    Ok(Mark::new(self.value, start))
  }
}

#[cfg(test)]
mod test {
  use super::{NamedData, Picker, find_reg_data};
  use crate::scan::{JsonScanner, TomlScanner, YamlScanner};
  use std::path::PathBuf;

  /// A value read through escapes, or folded from several lines, isn't written as is in the file: replacing as many
  /// bytes from where it starts would corrupt the file, or panic in the middle of a character.
  #[test]
  fn values_not_written_as_read_are_not_replaced() {
    let cases = [
      (Picker::Json(JsonScanner::new("version")), "{\"version\": \"1.\\u0032.3\"}"),
      (Picker::Toml(TomlScanner::new("version")), "version = \"1.\\u0032.3\"\n"),
      (Picker::Yaml(YamlScanner::new("version")), "version: \"1.\\x32.3\"\n"),
      (Picker::Yaml(YamlScanner::new("version")), "version: |-\n  1.2\n  .3\n"),
      (Picker::Yaml(YamlScanner::new("version")), "version: \"\u{e9}\u{e9}\n \u{e9}\"\n")
    ];
    for (picker, data) in cases {
      let mut marked = picker.scan(NamedData::new(PathBuf::from("v"), data.to_string())).unwrap();
      let err = marked.set_value("1.2.4").unwrap_err();
      assert!(err.to_string().contains("isn't written as is"), "{:?}: {}", data, err);
      assert_eq!(marked.data, data);
    }
  }

  #[test]
  fn test_find_reg() {
    let data = r#"
This is text.
Current rev is "v1.2.3" because it is."#;

    let mark = find_reg_data(data, "v(\\d+\\.\\d+\\.\\d+)").unwrap();
    assert_eq!("1.2.3", mark.value());
    assert_eq!(32, mark.start());
  }
}

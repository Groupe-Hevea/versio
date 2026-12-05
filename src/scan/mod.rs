mod json;
mod nth;
pub mod parts;
mod toml;
mod xml;
mod yaml;

pub use self::json::JsonScanner;
pub use self::toml::TomlScanner;
pub use self::xml::XmlScanner;
pub use self::yaml::YamlScanner;
use crate::errors::Result;
use crate::mark::{Mark, MarkedData, NamedData};
use regex::Regex;

/// Finds a value in the content of a file.
pub trait Scanner {
  fn find(&self, data: &str) -> Result<Mark>;

  fn find_version(&self, data: &str) -> Result<Mark> {
    let mark = self.find(data)?;
    mark.validate_version()?;
    Ok(mark)
  }

  fn scan(&self, data: NamedData) -> Result<MarkedData> {
    let mark = self.find(data.data())?;
    Ok(data.mark(mark))
  }
}

pub fn find_reg_data(data: &str, pattern: &str) -> Result<Mark> { find_regex(data, &Regex::new(pattern)?) }

/// The first capture group of `pattern` in `data`.
pub fn find_regex(data: &str, pattern: &Regex) -> Result<Mark> {
  let found = pattern.captures(data).ok_or_else(|| bad!("No match for {}", pattern))?;
  let item = found.get(1).ok_or_else(|| bad!("No capture group in {}.", pattern))?;
  let value = item.as_str().to_string();
  let index = item.start();
  Ok(Mark::new(value, index))
}

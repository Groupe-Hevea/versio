//! Error handling for Versio is all based on `anyhow`.

pub use anyhow::{Context, Error, Result};

/// The standard output went away, as when `versio plan | head` has the lines it wanted: nothing went wrong.
#[derive(Debug)]
pub struct ClosedOutput;

impl std::fmt::Display for ClosedOutput {
  fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { write!(f, "The standard output is closed.") }
}

impl std::error::Error for ClosedOutput {}

#[macro_export]
macro_rules! err {
  ($($arg:tt)*) => (std::result::Result::Err(anyhow::anyhow!($($arg)*)))
}

#[macro_export]
macro_rules! bad {
  ($($arg:tt)*) => (anyhow::anyhow!($($arg)*))
}

#[macro_export]
macro_rules! bail {
  ($($arg:tt)*) => (anyhow::bail!($($arg)*))
}

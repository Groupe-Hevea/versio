//! Error handling for Versio is all based on `anyhow`.

pub use anyhow::{Context, Error, Result};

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

#[macro_export]
macro_rules! assert_ok {
  ($t:expr_2021, $($er:tt)*) => {
    match ($t).then(|| ()).ok_or_else(|| $crate::bad!($($er)*)) {
      Ok(v) => v,
      Err(e) => return $crate::err!(e)
    }
  }
}

//! The preferences of the user, in `~/.versio/prefs.toml` and the environment.

use crate::errors::Result;
use crate::git::Auth;
use serde::Deserialize;

const USER_PREFS_DIR: &str = ".versio";
const USER_PREFS_FILE: &str = "prefs.toml";

/// Read the user preferences file, with some values override with environment variables.
pub fn read_env_prefs() -> Result<UserPrefs> {
  read_user_prefs().map(|mut prefs| {
    // A workflow sets an empty token when its secret doesn't exist: that is none.
    if let Some(token) = std::env::var("GITHUB_TOKEN").ok().filter(|token| !token.is_empty()) {
      prefs.auth.get_or_insert_with(|| Auth::new(None)).set_github_token(Some(token));
    }
    prefs
  })
}

fn read_user_prefs() -> Result<UserPrefs> {
  let homefile = dirs::home_dir().map(|h| h.join(USER_PREFS_DIR).join(USER_PREFS_FILE));
  let homefile = match homefile {
    Some(f) => f,
    None => return Ok(Default::default())
  };
  if !homefile.exists() {
    return Ok(Default::default());
  }

  let user_prefs: UserPrefs = toml::from_str(&std::fs::read_to_string(homefile)?)?;
  Ok(user_prefs)
}

#[derive(Deserialize, Debug, Default)]
pub struct UserPrefs {
  auth: Option<Auth>
}

impl UserPrefs {
  pub fn auth(&self) -> &Option<Auth> { &self.auth }
}

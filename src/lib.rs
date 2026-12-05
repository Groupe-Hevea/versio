//! Versio is a version management utility.

#[macro_use]
pub mod errors;
pub mod commands;
pub mod init;
pub(crate) mod scan;
pub mod vcs;

mod analyze;
mod config;
mod git;
mod github;
mod mark;
mod mono;
mod output;
mod plan;
mod prefs;
mod release;
mod shell;
mod snapshot;
mod template;
mod version;

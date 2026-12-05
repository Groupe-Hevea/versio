//! Versio is a version management utility.

#![forbid(unsafe_code)]

#[macro_use]
pub mod errors;
pub mod cli;

mod analyze;
mod commands;
mod config;
#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;
mod git;
mod github;
mod init;
mod mark;
mod mono;
mod output;
mod plan;
mod prefs;
mod release;
mod scan;
mod shell;
mod snapshot;
mod template;
mod vcs;
mod version;

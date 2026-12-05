//! The `.versio-paused` file, which `release --pause commit` writes and `release --resume` reads. It is a contract
//! between two runs, possibly of different versio builds: its shape is frozen here, apart from the types of a release.

use super::commit::CommitState;
use super::staging::StateWrite;
use crate::config::ProjectId;
use crate::errors::Result;
use crate::git::CommitConfig;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{File, OpenOptions};
use std::io::BufReader;
use std::path::PathBuf;

pub const PAUSED_FILE: &str = ".versio-paused";

/// Writes the paused file of a release staged and written, but not yet committed.
pub fn write(state: CommitState) -> Result<()> {
  let file = OpenOptions::new().create(true).write(true).truncate(true).open(PAUSED_FILE)?;
  serde_json::to_writer(file, &Paused::from(state))?;
  Ok(())
}

/// Reads the paused file, to resume its release.
pub fn read() -> Result<CommitState> {
  let paused: Paused = serde_json::from_reader(BufReader::new(File::open(PAUSED_FILE)?))?;
  paused.try_into()
}

#[derive(Deserialize, Serialize)]
struct Paused {
  write: PausedWrite,
  did_write: bool,
  /// Files versio wrote, which must be committed even if they're new (like a first changelog). Missing from the
  /// files paused before it existed.
  #[serde(default)]
  written: Vec<PathBuf>,
  prev_tag: String,
  last_commits: BTreeMap<ProjectId, String>,
  old_tags: BTreeMap<ProjectId, String>,
  advance_prev: bool,
  commit_config: CommitConfig
}

#[derive(Deserialize, Serialize)]
struct PausedWrite {
  /// The staged files and setter commands: versio runs them before it pauses, so they're always empty, and resuming
  /// ignores them.
  writes: Vec<serde_json::Value>,
  proj_writes: BTreeSet<ProjectId>,
  commands: Vec<serde_json::Value>,
  proj_commands: BTreeSet<ProjectId>,
  tag_head: Vec<String>,
  tag_commit: HashMap<String, String>,
  tag_head_or_last: Vec<(String, ProjectId)>,
  new_tags: BTreeMap<ProjectId, String>
}

impl From<CommitState> for Paused {
  fn from(state: CommitState) -> Paused {
    let CommitState { write, did_write, written, prev_tag, last_commits, old_tags, advance_prev, commit_config } =
      state;
    debug_assert!(write.writes.is_empty() && write.commands.is_empty(), "paused before writing");
    let StateWrite { proj_writes, proj_commands, tag_head, tag_commit, tag_head_or_last, new_tags, .. } = write;
    let write = PausedWrite {
      writes: Vec::new(),
      proj_writes,
      commands: Vec::new(),
      proj_commands,
      tag_head,
      tag_commit,
      tag_head_or_last,
      new_tags
    };
    Paused { write, did_write, written, prev_tag, last_commits, old_tags, advance_prev, commit_config }
  }
}

impl TryFrom<Paused> for CommitState {
  type Error = crate::errors::Error;

  fn try_from(paused: Paused) -> Result<CommitState> {
    let Paused { write, did_write, written, prev_tag, last_commits, old_tags, advance_prev, commit_config } = paused;
    let PausedWrite { proj_writes, proj_commands, tag_head, tag_commit, tag_head_or_last, new_tags, .. } = write;
    // This versio never stages tags to move to HEAD or to a commit: a file that has some was paused by another build.
    if !tag_head.is_empty() || !tag_commit.is_empty() {
      bail!(
        "{} has tags to move (`tag_head` or `tag_commit`) that this versio can't apply: resume with the versio that \
         paused, or use `release --abort`.",
        PAUSED_FILE
      );
    }
    let write = StateWrite {
      writes: Vec::new(),
      proj_writes,
      commands: Vec::new(),
      proj_commands,
      tag_head,
      tag_commit,
      tag_head_or_last,
      new_tags
    };
    Ok(CommitState { write, did_write, written, prev_tag, last_commits, old_tags, advance_prev, commit_config })
  }
}

#[cfg(test)]
mod test {
  use super::{CommitState, Paused};
  use crate::config::ProjectId;
  use std::path::PathBuf;

  /// A `.versio-paused` file in the format `release --pause commit` writes, with a major subproject among its ids.
  const PAUSED: &str = include_str!("../../tests/fixtures/versio-paused.json");

  fn read(json: &str) -> crate::errors::Result<CommitState> { serde_json::from_str::<Paused>(json).unwrap().try_into() }

  #[test]
  fn paused_file_round_trips() {
    let state = read(PAUSED).unwrap();
    assert!(state.did_write);
    assert!(state.advance_prev);
    assert_eq!(state.prev_tag, "versio-prev");
    assert_eq!(state.written, ["Version.toml", "CHANGELOG.md", "lib/v1/package.json"].map(PathBuf::from));
    assert_eq!(state.last_commits[&ProjectId::new(3, vec![1])], "89abcdef0123456789abcdef0123456789abcdef");
    assert_eq!(state.old_tags[&ProjectId::from_id(2)], "0.3.0");
    assert_eq!(state.write.new_tags[&ProjectId::new(3, vec![1])], "1.0.1");
    assert_eq!(state.commit_config.message(), "chore(versio): generate release");
    assert_eq!(serde_json::to_string(&Paused::from(state)).unwrap(), PAUSED.trim_end());
  }

  /// Files paused by versio before `written` existed still resume.
  #[test]
  fn paused_file_without_written() {
    let legacy = PAUSED.replace(r#""written":["Version.toml","CHANGELOG.md","lib/v1/package.json"],"#, "");
    assert_ne!(legacy, PAUSED);
    assert!(read(&legacy).unwrap().written.is_empty());
  }

  /// Tags to move to HEAD or to a commit can't be resumed: this versio never stages them.
  #[test]
  fn paused_file_with_tag_moves_is_refused() {
    for (field, moves) in
      [(r#""tag_head":[]"#, r#""tag_head":["v9.9.9"]"#), (r#""tag_commit":{}"#, r#""tag_commit":{"v9.9.9":"0123"}"#)]
    {
      let legacy = PAUSED.replace(field, moves);
      assert_ne!(legacy, PAUSED);
      let err = read(&legacy).err().expect("refused");
      assert!(err.to_string().contains("tag_head"), "{err}");
    }
  }
}

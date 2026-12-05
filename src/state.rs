//! The mechanisms used to read and write state, both current and historical.

use crate::config::{CommitConfig, HookSet, ProjectId};
use crate::errors::{Context as _, Result};
use crate::git::{FromTagBuf, Repo, Slice};
use crate::mark::{NamedData, Picker};
use path_slash::{PathBufExt as _, PathExt as _};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::OpenOptions;
use std::mem::take;
use std::path::{Path, PathBuf};
use tracing::{trace, warn};

pub trait StateRead: FilesRead {
  fn latest_tag(&self, proj: &ProjectId) -> Option<&String>;
}

impl<S: StateRead> StateRead for &S {
  fn latest_tag(&self, proj: &ProjectId) -> Option<&String> { <S as StateRead>::latest_tag(*self, proj) }
}

pub trait FilesRead {
  fn has_file(&self, path: &Path) -> Result<bool>;
  fn read_file(&self, path: &Path) -> Result<String>;
  fn subdirs(&self, root: Option<&String>, regex: &str) -> Result<Vec<String>>;
}

impl<F: FilesRead> FilesRead for &F {
  fn has_file(&self, path: &Path) -> Result<bool> { <F as FilesRead>::has_file(*self, path) }
  fn read_file(&self, path: &Path) -> Result<String> { <F as FilesRead>::read_file(*self, path) }
  fn subdirs(&self, root: Option<&String>, regex: &str) -> Result<Vec<String>> {
    <F as FilesRead>::subdirs(*self, root, regex)
  }
}

pub struct CurrentState {
  files: CurrentFiles,
  tags: OldTags
}

impl FilesRead for CurrentState {
  fn has_file(&self, path: &Path) -> Result<bool> { self.files.has_file(path) }
  fn read_file(&self, path: &Path) -> Result<String> { self.files.read_file(path) }
  fn subdirs(&self, root: Option<&String>, regex: &str) -> Result<Vec<String>> { self.files.subdirs(root, regex) }
}

impl StateRead for CurrentState {
  fn latest_tag(&self, proj: &ProjectId) -> Option<&String> { self.tags.latest(proj) }
}

impl CurrentState {
  pub fn new(root: PathBuf, tags: OldTags) -> CurrentState { CurrentState { files: CurrentFiles::new(root), tags } }
  pub fn old_tags(&self) -> &OldTags { &self.tags }
}

pub struct CurrentFiles {
  root: PathBuf
}

impl FilesRead for CurrentFiles {
  fn has_file(&self, path: &Path) -> Result<bool> { Ok(self.root.join(path).exists()) }
  fn read_file(&self, path: &Path) -> Result<String> { Ok(std::fs::read_to_string(self.root.join(path))?) }

  fn subdirs(&self, root: Option<&String>, regex: &str) -> Result<Vec<String>> {
    let filter = Regex::new(regex)?;
    let root = root.map(|s| s.as_str()).unwrap_or(".");
    self
      .root
      .join(PathBuf::from_slash(root))
      .read_dir()?
      .filter_map(|e| e.map(|e| e.file_name().into_string().ok()).transpose())
      .filter(|n| n.as_ref().map(|n| filter.is_match(n)).unwrap_or(true))
      .map(|r| r.map_err(|e| e.into()))
      .collect()
  }
}

impl CurrentFiles {
  pub fn new(root: PathBuf) -> CurrentFiles { CurrentFiles { root } }
}

pub struct PrevState<'r> {
  files: PrevFiles<'r>,
  tags: OldTags
}

impl FilesRead for PrevState<'_> {
  fn has_file(&self, path: &Path) -> Result<bool> { self.files.has_file(path) }
  fn read_file(&self, path: &Path) -> Result<String> { self.files.read_file(path) }
  fn subdirs(&self, root: Option<&String>, regex: &str) -> Result<Vec<String>> { self.files.subdirs(root, regex) }
}

impl StateRead for PrevState<'_> {
  fn latest_tag(&self, proj: &ProjectId) -> Option<&String> { self.tags.latest(proj) }
}

impl<'r> PrevState<'r> {
  pub fn new(slice: Slice<'r>, tags: OldTags) -> Self { Self { files: PrevFiles::new(slice), tags } }
}

pub struct PrevFiles<'r> {
  slice: Slice<'r>
}

impl FilesRead for PrevFiles<'_> {
  fn has_file(&self, path: &Path) -> Result<bool> { self.slice.has_blob(&path.to_slash_lossy()) }
  fn read_file(&self, path: &Path) -> Result<String> { read_from_slice(&self.slice, path) }

  fn subdirs(&self, root: Option<&String>, regex: &str) -> Result<Vec<String>> { self.slice.subdirs(root, regex) }
}

impl<'r> PrevFiles<'r> {
  pub fn from_slice(slice: Slice<'r>) -> Result<Self> { Ok(Self::new(slice)) }

  pub fn new(slice: Slice<'r>) -> Self { Self { slice } }
  pub fn slice_to(&self, spec: FromTagBuf) -> Result<PrevFiles<'r>> { PrevFiles::from_slice(self.slice.slice(spec)) }
}

#[derive(Debug)]
pub struct OldTags {
  current: BTreeMap<ProjectId, String>,
  prev: BTreeMap<ProjectId, String>
}

impl OldTags {
  pub fn new(current: BTreeMap<ProjectId, String>, prev: BTreeMap<ProjectId, String>) -> OldTags {
    OldTags { current, prev }
  }

  pub fn latest(&self, proj: &ProjectId) -> Option<&String> { self.current.get(proj) }
  pub fn current(&self) -> &BTreeMap<ProjectId, String> { &self.current }

  pub fn slice_to_prev(&self) -> Result<OldTags> { Ok(OldTags::new(self.prev.clone(), BTreeMap::new())) }
}

#[derive(Deserialize, Serialize)]
pub struct StateWrite {
  writes: Vec<FileWrite>,
  proj_writes: BTreeSet<ProjectId>,
  commands: Vec<SetCommand>,
  proj_commands: BTreeSet<ProjectId>,
  tag_head: Vec<String>,
  tag_commit: HashMap<String, String>,
  tag_head_or_last: Vec<(String, ProjectId)>,
  new_tags: BTreeMap<ProjectId, String>
}

impl Default for StateWrite {
  fn default() -> StateWrite { StateWrite::new() }
}

impl StateWrite {
  pub fn new() -> StateWrite {
    StateWrite {
      writes: Vec::new(),
      proj_writes: BTreeSet::new(),
      commands: Vec::new(),
      proj_commands: BTreeSet::new(),
      tag_head: Vec::new(),
      tag_commit: HashMap::new(),
      tag_head_or_last: Vec::new(),
      new_tags: BTreeMap::new()
    }
  }

  pub fn write_file<C: ToString>(
    &mut self, file: PathBuf, content: C, proj_id: &ProjectId, changelog: bool
  ) -> Result<()> {
    self.writes.push(FileWrite::Write { path: file, val: content.to_string(), changelog });
    self.proj_writes.insert(proj_id.clone());
    Ok(())
  }

  pub fn update_mark<C: ToString>(&mut self, pick: PickPath, content: C, proj_id: &ProjectId) -> Result<()> {
    self.writes.push(FileWrite::Update { pick, val: content.to_string() });
    self.proj_writes.insert(proj_id.clone());
    Ok(())
  }

  pub fn send_cmd(&mut self, cmd: String, val: String, root: Option<String>, proj_id: &ProjectId) -> Result<()> {
    self.commands.push(SetCommand::new(cmd, val, root));
    self.proj_commands.insert(proj_id.clone());
    Ok(())
  }

  pub fn tag_head_or_last<T: ToString>(&mut self, vers: &str, tag: T, proj: &ProjectId) -> Result<()> {
    let tag = tag.to_string();
    trace!("head_or_last on {} tagged with {}.", proj, tag);
    self.tag_head_or_last.push((tag, proj.clone()));
    self.new_tags.insert(proj.clone(), vers.to_string());
    Ok(())
  }

  pub fn write_changelogs(&mut self) -> Result<()> {
    // TODO(later): we're probably not going to do anything else after this, but should we remove the changelogs
    // from `self.writes`, just in case?
    for write in self.writes.iter().filter(|w| w.is_changelog()) {
      write.write()?;
    }
    Ok(())
  }

  /// Writes, then commits and publishes unless `data.pause`; returns whether a commit was made.
  pub fn commit(&mut self, repo: &Repo, data: CommitArgs) -> Result<bool> {
    for write in &self.writes {
      write.write()?;
    }
    // Setter commands change files too, even if versio doesn't know which ones.
    let did_write = !self.writes.is_empty() || !self.commands.is_empty();
    let written = self.writes.iter().map(|w| w.path().to_path_buf()).collect();
    self.writes.clear();

    for cmd in &self.commands {
      cmd.exec()?;
    }
    self.commands.clear();

    for proj_id in &self.proj_writes {
      if let Some((root, hooks)) = data.hooks.get(proj_id) {
        hooks.execute_post_write(root)?;
      }
    }

    let me = take(self);
    let prev_tag = data.prev_tag.to_string();
    let last_commits = data.last_commits.clone();
    let old_tags = data.old_tags.clone();
    let mut commit_state = CommitState::new(
      me,
      did_write,
      written,
      prev_tag,
      last_commits,
      old_tags,
      data.advance_prev,
      repo.commit_config().clone()
    );

    if data.pause {
      let file = OpenOptions::new().create(true).write(true).truncate(true).open(".versio-paused")?;
      serde_json::to_writer(file, &commit_state)?;
      Ok(false)
    } else {
      commit_state.resume(repo)
    }
  }
}

pub struct CommitArgs<'a> {
  prev_tag: &'a str,
  last_commits: &'a BTreeMap<ProjectId, String>,
  old_tags: &'a BTreeMap<ProjectId, String>,
  advance_prev: bool,
  hooks: &'a BTreeMap<ProjectId, (Option<&'a String>, &'a HookSet)>,
  pause: bool
}

impl<'a> CommitArgs<'a> {
  pub fn new(
    prev_tag: &'a str, last_commits: &'a BTreeMap<ProjectId, String>, old_tags: &'a BTreeMap<ProjectId, String>,
    advance_prev: bool, hooks: &'a BTreeMap<ProjectId, (Option<&'a String>, &'a HookSet)>, pause: bool
  ) -> CommitArgs<'a> {
    CommitArgs { prev_tag, last_commits, old_tags, advance_prev, hooks, pause }
  }
}

fn fill_from_old(old: &BTreeMap<ProjectId, String>, new_tags: &mut BTreeMap<ProjectId, String>) {
  for (proj_id, tag) in old {
    if !new_tags.contains_key(proj_id) {
      new_tags.insert(proj_id.clone(), tag.clone());
    }
  }
}

/// A command to commit, tag, and push everything
#[derive(Deserialize, Serialize)]
pub struct CommitState {
  write: StateWrite,
  did_write: bool,
  /// Files versio wrote, which must be committed even if they're new (like a first changelog).
  #[serde(default)]
  written: Vec<PathBuf>,
  prev_tag: String,
  last_commits: BTreeMap<ProjectId, String>,
  old_tags: BTreeMap<ProjectId, String>,
  advance_prev: bool,
  commit_config: CommitConfig
}

impl CommitState {
  #[allow(clippy::too_many_arguments)]
  pub fn new(
    write: StateWrite, did_write: bool, written: Vec<PathBuf>, prev_tag: String,
    last_commits: BTreeMap<ProjectId, String>, old_tags: BTreeMap<ProjectId, String>, advance_prev: bool,
    commit_config: CommitConfig
  ) -> CommitState {
    CommitState { write, did_write, written, prev_tag, last_commits, old_tags, advance_prev, commit_config }
  }

  pub fn commit_config(&self) -> &CommitConfig { &self.commit_config }

  /// Commits, tags and publishes; returns whether a commit was made.
  pub fn resume(&mut self, repo: &Repo) -> Result<bool> {
    let committed = if self.did_write {
      trace!("Wrote files, so committing.");
      let written: Vec<&Path> = self.written.iter().map(|p| p.as_path()).collect();
      repo.commit(&written)?
    } else {
      trace!("No files written, so not committing.");
      false
    };

    for tag in &self.write.tag_head {
      repo.update_tag_head(tag)?;
    }
    self.write.tag_head.clear();

    for (tag, proj_id) in &self.write.tag_head_or_last {
      if self.write.proj_writes.contains(proj_id) || self.write.proj_commands.contains(proj_id) {
        repo.update_tag_head(tag)?;
      } else if let Some(oid) = self.last_commits.get(proj_id) {
        repo.update_tag(tag, oid)?;
      } else {
        warn!("Latest commit for project {} unknown: tagging head.", proj_id);
        repo.update_tag_head(tag)?;
      }
    }
    self.write.tag_head_or_last.clear();
    self.write.proj_writes.clear();

    for (tag, oid) in &self.write.tag_commit {
      repo.update_tag(tag, oid)?;
    }
    self.write.tag_commit.clear();

    if self.advance_prev {
      fill_from_old(&self.old_tags, &mut self.write.new_tags);
      let msg = serde_json::to_string(&PrevTagMessage::new(std::mem::take(&mut self.write.new_tags)))?;
      repo.update_tag_head_anno(&self.prev_tag, &msg)?;
    }

    repo.publish()?;

    Ok(committed)
  }
}

#[derive(Deserialize, Serialize, Default)]
pub struct PrevTagMessage {
  versions: BTreeMap<ProjectId, String>
}

impl PrevTagMessage {
  pub fn new(versions: BTreeMap<ProjectId, String>) -> PrevTagMessage { PrevTagMessage { versions } }
  pub fn into_versions(self) -> BTreeMap<ProjectId, String> { self.versions }
}

#[derive(Deserialize, Serialize)]
enum FileWrite {
  Write { path: PathBuf, val: String, changelog: bool },
  Update { pick: PickPath, val: String }
}

impl FileWrite {
  fn path(&self) -> &Path {
    match self {
      FileWrite::Write { path, .. } => path,
      FileWrite::Update { pick, .. } => &pick.file
    }
  }

  pub fn is_changelog(&self) -> bool {
    match self {
      FileWrite::Write { changelog, .. } => *changelog,
      FileWrite::Update { .. } => false
    }
  }

  pub fn write(&self) -> Result<()> {
    match self {
      FileWrite::Write { path, val, .. } => {
        Ok(std::fs::write(path, val).with_context(|| format!("Can't write to {}", path.to_string_lossy()))?)
      }
      // FileWrite::Append { path, val } => {
      //   let mut file = OpenOptions::new().append(true).open(path)?;
      //   Ok(file.write_all(val.as_bytes())?)
      // }
      FileWrite::Update { pick, val } => pick.write_value(val)
    }
  }
}

#[derive(Deserialize, Serialize)]
struct SetCommand {
  root: Option<String>,
  cmd: String,
  val: String
}

impl SetCommand {
  pub fn new(cmd: String, val: String, root: Option<String>) -> SetCommand { SetCommand { cmd, val, root } }

  pub fn exec(&self) -> Result<()> {
    use std::process::Command;

    let mut command = Command::new("bash");
    if let Some(root) = self.root.as_ref() {
      command.current_dir(root);
    }
    // The value goes in as `$1`, so the shell never parses it.
    let full_command = format!("{} \"$1\"", self.cmd);
    let status = command.args(["-e", "-c", &full_command, "versio-set", &self.val]).status()?;
    if !status.success() {
      bail!("Unable to run setter {}.", self.cmd);
    } else {
      Ok(())
    }
  }
}

#[derive(Deserialize, Serialize)]
pub struct PickPath {
  file: PathBuf,
  picker: Picker,
  /// A missing file or value is skipped with a warning.
  #[serde(default)]
  optional: bool
}

impl PickPath {
  pub fn new(file: PathBuf, picker: Picker, optional: bool) -> PickPath { PickPath { file, picker, optional } }

  pub fn write_value(&self, val: &str) -> Result<()> {
    let mark = std::fs::read_to_string(&self.file)
      .with_context(|| format!("Can't read file {}.", self.file.to_string_lossy()))
      .and_then(|data| self.picker.scan(NamedData::new(self.file.clone(), data)));
    match mark {
      Ok(mut mark) => mark.write_new_value(val),
      Err(e) if self.optional => {
        warn!("Skipping optional {}: {:#}", self.file.to_string_lossy(), e);
        Ok(())
      }
      Err(e) => Err(e)
    }
  }
}

pub fn read_from_slice<P: AsRef<Path>>(slice: &Slice, path: P) -> Result<String> {
  let path = path.as_ref().to_slash_lossy();
  let blob = slice.blob(&path)?;
  String::from_utf8(blob).with_context(|| format!("Not UTF8 content: {}", path))
}

#[cfg(test)]
mod test {
  use super::CommitState;
  use crate::config::ProjectId;
  use std::path::PathBuf;

  /// A `.versio-paused` file in the format `release --pause commit` writes, with a major subproject among its ids.
  const PAUSED: &str = include_str!("../tests/fixtures/versio-paused.json");

  #[test]
  fn paused_file_round_trips() {
    let state: CommitState = serde_json::from_str(PAUSED).unwrap();
    assert!(state.did_write);
    assert!(state.advance_prev);
    assert_eq!(state.prev_tag, "versio-prev");
    assert_eq!(state.written, ["Version.toml", "CHANGELOG.md", "lib/v1/package.json"].map(PathBuf::from));
    assert_eq!(state.last_commits[&ProjectId::new(3, vec![1])], "89abcdef0123456789abcdef0123456789abcdef");
    assert_eq!(state.old_tags[&ProjectId::from_id(2)], "0.3.0");
    assert_eq!(state.write.new_tags[&ProjectId::new(3, vec![1])], "1.0.1");
    assert_eq!(state.commit_config.message(), "chore(versio): generate release");
    assert_eq!(serde_json::to_string(&state).unwrap(), PAUSED.trim_end());
  }

  /// Files paused by versio before `written` existed still resume.
  #[test]
  fn paused_file_without_written() {
    let legacy = PAUSED.replace(r#""written":["Version.toml","CHANGELOG.md","lib/v1/package.json"],"#, "");
    assert_ne!(legacy, PAUSED);
    let state: CommitState = serde_json::from_str(&legacy).unwrap();
    assert!(state.written.is_empty());
  }
}

//! A monorepo can read and alter the current state of all projects.

use crate::analyze::{Analysis, analyze};
use crate::config::{ConfigFile, Project, ProjectId, find_root};
use crate::errors::{Context as _, Result};
use crate::git::{CommitConfig, FromTagBuf, FullPr, Repo};
use crate::github::{Changes, changes};
use crate::plan::build::build_plan;
use crate::plan::decide::{Decided, decide};
use crate::plan::last_commits::find_last_commits;
use crate::plan::model::{Changelog, Plan};
use crate::plan::past_coverage::PastCoverage;
use crate::prefs::{UserPrefs, read_env_prefs};
use crate::release::staging::{CommitArgs, StateWrite};
use crate::snapshot::tags::find_old_tags;
use crate::snapshot::{ProjLine, Snapshot};
use crate::template::{construct_changelog_html, read_template};
use crate::vcs::{VcsLevel, VcsState};
use crate::version::Size;
use path_slash::PathBufExt as _;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tracing::trace;

pub struct Mono {
  current: Snapshot<'static>,
  next: StateWrite,
  repo: Repo,
  user_prefs: UserPrefs,
  /// What the projects covered at the commits that the plan walked, which finding the last commits walks again.
  past: RefCell<PastCoverage>
}

impl Mono {
  pub fn here(vcs: VcsState) -> Result<Mono> { Mono::open(".", vcs) }

  pub fn open<P: AsRef<Path>>(dir: P, vcs: VcsState) -> Result<Mono> {
    let root = find_working_dir(dir.as_ref(), *vcs.level(), false)?;

    // A command that writes first brings the branch up to the remote: the config it reads is that of what it releases.
    let mut repo = Repo::open(dir.as_ref(), vcs, CommitConfig::default())?;
    repo.catch_up_head()?;
    let file = ConfigFile::from_dir(&root)?;
    trace!("Using commit message: {}", file.commit_config().message());
    repo.set_commit_config(file.commit_config().clone());
    let projects = file.projects().iter();
    let old_tags = find_old_tags(projects, file.prev_tag(), &repo)?;
    let current = Snapshot::current(root, file, old_tags);
    let next = StateWrite::default();
    let user_prefs = read_env_prefs()?;

    Ok(Mono { current, next, repo, user_prefs, past: RefCell::default() })
  }

  pub fn check_branch(&self) -> std::result::Result<(), (String, String)> {
    let (Ok(branch_name), Some(cfg_name)) = (self.repo.branch_name(), self.current.config().branch()) else {
      return Ok(());
    };
    match branch_name {
      Some(branch_name) if branch_name == cfg_name => Ok(()),
      Some(branch_name) => Err((cfg_name.clone(), branch_name.clone())),
      None => Err((cfg_name.clone(), "((No branch))".to_string()))
    }
  }

  pub fn write_changelogs(&mut self) -> Result<()> { self.next.write_changelogs() }

  /// Commits (or pauses before) what was written. Only then is the last commit of each project looked for: it can take
  /// long on a long history, and the commands that don't commit don't need it.
  pub fn commit(mut self, advance_prev: bool, pause: bool) -> Result<bool> {
    let last_commits = find_last_commits(self.current.config(), &self.repo, self.past.get_mut())?;
    self.next.commit(
      &self.repo,
      CommitArgs::new(
        self.current.config().prev_tag(),
        &last_commits,
        self.current.old_tags().current(),
        advance_prev,
        &self.current.config().hooks(),
        pause
      )
    )
  }

  pub fn get_project(&self, id: &ProjectId) -> Result<&Project> { self.current.config().project(id) }

  pub fn write_chains(&mut self, ids: &[(ProjectId, ProjectId)], vers: &BTreeMap<ProjectId, String>) -> Result<()> {
    for (id, dpid) in ids {
      let dproj = self
        .current
        .config()
        .get_project(dpid)
        .ok_or_else(|| bad!("No such dependent {} project for {}.", dpid, id))?;
      let deps = dproj.depends().get(id).ok_or_else(|| bad!("No such depends {} in project {}.", id, dpid))?;
      let val = vers.get(id).ok_or_else(|| bad!("No new value for {}.", id))?;
      deps.write_values(&mut self.next, dproj.root(), val, dpid)?;
    }
    Ok(())
  }

  /// The decision of each project of `plan`, in its order, from one read of the previous release. Each project
  /// keeps its own error, for a command that skips it.
  pub fn decisions(&self, plan: &Plan) -> Result<Vec<Result<Decided>>> {
    if plan.incrs().is_empty() {
      return Ok(Vec::new());
    }
    let prev = self.current.previous(&self.repo)?;
    Ok(plan.incrs().iter().map(|(id, (size, _))| self.decided(&prev, id, *size)).collect())
  }

  fn decided(&self, prev: &Snapshot, id: &ProjectId, size: Size) -> Result<Decided> {
    let curt =
      self.current.version(self.get_project(id)?).with_context(|| format!("Unable to find project {} value.", id))?;
    let prev = prev.get_value(id).with_context(|| format!("Unable to find prev {} value.", id))?;
    let decision = decide(size, prev.as_deref(), &curt)?;
    Ok(Decided { prev, curt, decision })
  }

  pub fn diff(&self) -> Result<Analysis> {
    let prev = self.current.previous(&self.repo)?;

    let curt_annotate = self.current.annotate()?;
    let prev_annotate = prev.annotate()?;

    Ok(analyze(prev_annotate, curt_annotate))
  }

  pub fn current(&self) -> &Snapshot<'static> { &self.current }
  pub fn repo(&self) -> &Repo { &self.repo }

  pub fn set_by_id(&mut self, id: &ProjectId, val: &str) -> Result<()> {
    self.do_project_write(id, move |p, n| p.set_value(n, val))
  }

  pub fn forward_by_id(&mut self, id: &ProjectId, val: &str) -> Result<()> {
    self.do_project_write(id, move |p, n| p.forward_tag(n, val))
  }

  pub fn lock_by_id(&mut self, id: &ProjectId, val: &str) -> Result<()> {
    self.do_project_write(id, move |p, n| {
      p.lock_tag(n, val);
      Ok(())
    })
  }

  /// Stages the changelog of a project's new version, unless it has no changelog or nothing to log: returns its
  /// path.
  pub async fn write_changelog(
    &mut self, id: &ProjectId, changelog: &Changelog, new_vers: &str
  ) -> Result<Option<PathBuf>> {
    let proj = self.current.config().project(id)?;
    if changelog.is_empty() {
      return Ok(None);
    }
    let Some((log_path, template)) = proj.changelog() else { return Ok(None) };

    let log_path = PathBuf::from_slash(log_path.as_ref());
    let old_content = extract_old_content(&log_path)?;
    let tmpl = read_template(template, proj.root().map(PathBuf::from_slash).as_deref(), true).await?;
    let line = ProjLine::from_version(proj, new_vers.to_string());
    self.next.write_file(
      log_path.clone(),
      construct_changelog_html(changelog, line, old_content, tmpl)?,
      proj.id(),
      true
    );
    Ok(Some(log_path))
  }

  fn do_project_write<F, T>(&mut self, id: &ProjectId, f: F) -> Result<T>
  where
    F: FnOnce(&Project, &mut StateWrite) -> Result<T>
  {
    let proj = self.current.config().project(id)?;
    f(proj, &mut self.next)
  }

  pub fn check(&self) -> Result<()> { self.current.check() }

  pub async fn keyed_files(&self) -> Result<Vec<(String, String)>> {
    let changes = self.changes().await?;
    let prs = changes.into_groups().into_iter().filter(|pr| !pr.best_guess());

    let mut keyed = Vec::new();
    for pr in prs {
      keyed.extend(pr_keyed_files(&self.repo, &pr)?);
    }
    Ok(keyed)
  }

  pub async fn build_plan(&self) -> Result<Plan> {
    let changes = self.changes().await?;
    build_plan(&self.repo, self.current.config(), self.user_prefs.auth(), &changes, &mut self.past.borrow_mut())
  }

  pub async fn changes(&self) -> Result<Changes> {
    let base = FromTagBuf::new(self.current.config().prev_tag().to_string(), true);
    changes(self.user_prefs.auth(), &self.repo, base, "HEAD".into()).await
  }
}

/// The root of the projects: the working tree of the repository, or at level None the closest directory from `dir`
/// up that holds a config (`dir` itself if there is none and `allow_cwd`).
pub fn find_working_dir(dir: &Path, level: VcsLevel, allow_cwd: bool) -> Result<PathBuf> {
  if level != VcsLevel::None {
    return Repo::working_dir(dir);
  }
  match find_root(dir) {
    Ok(root) => Ok(root),
    Err(_) if allow_cwd => Ok(dir.to_path_buf()),
    Err(e) => Err(e)
  }
}

/// Extract everything in an old changelog between the `BEGIN CONTENT` and `END CONTENT` lines.
fn extract_old_content(path: &Path) -> Result<String> {
  if !path.exists() {
    return Ok("".into());
  }
  Ok(content_between_markers(&std::fs::read_to_string(path)?))
}

/// The lines between the first start marker and the last end marker: the content itself can hold markers, in the
/// message of a commit that is about them.
pub(crate) fn content_between_markers(full_content: &str) -> String {
  let lines: Vec<&str> =
    full_content.split('\n').skip_while(|l| !l.contains("### VERSIO BEGIN CONTENT ###")).skip(1).collect();
  let end = lines.iter().rposition(|l| l.contains("### VERSIO END CONTENT ###")).unwrap_or(lines.len());
  lines[.. end].join("\n")
}

fn pr_keyed_files(repo: &Repo, pr: &FullPr) -> Result<Vec<(String, String)>> {
  let Some(head_oid) = pr.head_oid() else { return Ok(Vec::new()) };

  let mut keyed = Vec::new();
  for cmt in repo.commits_between(pr.base(), *head_oid, false)? {
    let cmt = cmt?;
    if pr.has_exclude(&cmt.id()) {
      continue;
    }
    let files = cmt.files()?;
    let kind = cmt.kind();
    keyed.extend(files.iter().map(|f| (kind.clone(), f.clone())));
  }
  Ok(keyed)
}

#[cfg(test)]
mod test {
  use super::content_between_markers;

  #[test]
  fn content_with_markers_is_kept_whole() {
    let content = "new\nfix: the ### VERSIO END CONTENT ### marker\nand ### VERSIO BEGIN CONTENT ###\nold";
    let full =
      format!("head\n<!-- ### VERSIO BEGIN CONTENT ### -->\n{}\n<!-- ### VERSIO END CONTENT ### -->\nfoot", content);
    assert_eq!(content_between_markers(&full), content);
  }

  #[test]
  fn content_without_a_marker() {
    assert_eq!(content_between_markers("no\nmarker"), "");
    assert_eq!(content_between_markers("### VERSIO BEGIN CONTENT ###\nno\nend"), "no\nend");
    assert_eq!(content_between_markers("### VERSIO BEGIN CONTENT ###\n### VERSIO END CONTENT ###"), "");
  }
}

//! A monorepo can read and alter the current state of all projects.

use crate::analyze::{Analysis, analyze};
use crate::config::{ConfigFile, Project, ProjectId};
use crate::errors::Result;
use crate::git::{FromTagBuf, FullPr, Repo};
use crate::github::{Changes, changes};
use crate::plan::build::build_plan;
use crate::plan::last_commits::find_last_commits;
use crate::plan::model::{Changelog, Plan};
use crate::prefs::{UserPrefs, read_env_prefs};
use crate::release::staging::{CommitArgs, StateWrite};
use crate::snapshot::Snapshot;
use crate::snapshot::tags::find_old_tags;
use crate::template::write_changelog;
use crate::vcs::VcsState;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use tracing::trace;

pub struct Mono {
  current: Snapshot<'static>,
  next: StateWrite,
  last_commits: BTreeMap<ProjectId, String>,
  repo: Repo,
  user_prefs: UserPrefs
}

impl Mono {
  pub fn here(vcs: VcsState) -> Result<Mono> { Mono::open(".", vcs) }

  pub fn open<P: AsRef<Path>>(dir: P, vcs: VcsState) -> Result<Mono> {
    let root = Repo::find_working_dir(dir.as_ref(), *vcs.level(), false)?;

    // A little dance to construct a state and config.
    let file = ConfigFile::from_dir(&root)?;
    trace!("Using commit message: {}", file.commit_config().message());

    let repo = Repo::open(dir.as_ref(), vcs, file.commit_config().clone())?;
    let projects = file.projects().iter();
    let old_tags = find_old_tags(projects, file.prev_tag(), &repo)?;
    let last_commits = find_last_commits(&file, &repo)?;
    let current = Snapshot::current(root, file, old_tags);
    let next = StateWrite::new();
    let user_prefs = read_env_prefs()?;

    Ok(Mono { current, next, last_commits, repo, user_prefs })
  }

  pub fn check_branch(&self) -> std::result::Result<(), (String, String)> {
    match self.repo.branch_name() {
      Ok(branch_name) => {
        if let Some(branch_name) = branch_name {
          if let Some(cfg_name) = self.current.config().branch() {
            if branch_name != cfg_name { Err((cfg_name.clone(), branch_name.clone())) } else { Ok(()) }
          } else {
            Ok(())
          }
        } else if let Some(cfg_name) = self.current.config().branch() {
          Err((cfg_name.clone(), "((No branch))".to_string()))
        } else {
          Ok(())
        }
      }
      _ => Ok(())
    }
  }

  pub fn write_changelogs(&mut self) -> Result<()> { self.next.write_changelogs() }

  pub fn commit(&mut self, advance_prev: bool, pause: bool) -> Result<bool> {
    self.next.commit(
      &self.repo,
      CommitArgs::new(
        self.current.config().prev_tag(),
        &self.last_commits,
        self.current.old_tags().current(),
        advance_prev,
        &self.current.config().hooks(),
        pause
      )
    )
  }

  pub fn get_project(&self, id: &ProjectId) -> Result<&Project> {
    self.current.config().get_project(id).ok_or_else(|| bad!("No such project {}", id))
  }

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

  pub fn set_by_name(&mut self, name: &str, val: &str) -> Result<()> {
    let id = self.current.config().find_unique(name)?.clone();
    self.set_by_id(&id, val)
  }

  pub fn set_by_exact_name(&mut self, name: &str, val: &str) -> Result<()> {
    let id = self.current.config().find_exact(name)?.clone();
    self.set_by_id(&id, val)
  }

  pub fn set_by_only(&mut self, val: &str) -> Result<()> {
    let [solo] = self.current.config().projects() else { bail!("No solo project.") };
    let id = solo.id().clone();
    self.set_by_id(&id, val)
  }

  pub fn forward_by_id(&mut self, id: &ProjectId, val: &str) -> Result<()> {
    self.do_project_write(id, move |p, n| p.forward_tag(n, val))
  }

  pub fn lock_by_id(&mut self, id: &ProjectId, val: &str) -> Result<()> {
    self.do_project_write(id, move |p, n| p.lock_tag(n, val))
  }

  pub async fn write_changelog(
    &mut self, id: &ProjectId, changelog: &Changelog, new_vers: &str
  ) -> Result<Option<PathBuf>> {
    let proj = self.current.config().get_project(id).ok_or_else(|| bad!("No such project {}", id))?;
    write_changelog(proj, &mut self.next, changelog, new_vers).await
  }

  fn do_project_write<F, T>(&mut self, id: &ProjectId, f: F) -> Result<T>
  where
    F: FnOnce(&Project, &mut StateWrite) -> Result<T>
  {
    let proj = self.current.config().get_project(id).ok_or_else(|| bad!("No such project {}", id))?;
    f(proj, &mut self.next)
  }

  pub fn check(&self) -> Result<()> { self.current.check() }

  pub async fn keyed_files(&self) -> Result<Vec<(String, String)>> {
    let changes = self.changes().await?;
    let prs = changes.into_groups().into_values().filter(|pr| !pr.best_guess());

    let mut keyed = Vec::new();
    for pr in prs {
      keyed.extend(pr_keyed_files(&self.repo, &pr)?);
    }
    Ok(keyed)
  }

  pub async fn build_plan(&self) -> Result<Plan> {
    let changes = self.changes().await?;
    build_plan(&self.repo, self.current.config(), self.user_prefs.auth(), &changes)
  }

  pub async fn changes(&self) -> Result<Changes> {
    let base = FromTagBuf::new(self.current.config().prev_tag().to_string(), true);
    changes(self.user_prefs.auth(), &self.repo, base, "HEAD".into()).await
  }
}

fn pr_keyed_files(repo: &Repo, pr: &FullPr) -> Result<Vec<(String, String)>> {
  let Some(head_oid) = pr.head_oid() else { return Ok(Vec::new()) };

  let mut keyed = Vec::new();
  for cmt in repo.commits_between(pr.base_oid(), *head_oid, false)? {
    let cmt = cmt?;
    if pr.has_exclude(&cmt.id()) {
      continue;
    }
    let files = cmt.files()?;
    let kind = cmt.kind();
    keyed.extend(files.map(|f| (kind.clone(), f)));
  }
  Ok(keyed)
}

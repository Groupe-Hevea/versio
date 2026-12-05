//! Building the plan from the pull requests and commits since the previous release.

use super::model::{Changelog, ChangelogEntry, CommitMeta, LoggedCommit, LoggedPr, Plan, PlanInfo};
use super::past_coverage::PastCoverage;
use crate::config::{ConfigFile, Coverages, Depends, ProjectId};
use crate::errors::Result;
use crate::git::{Auth, CommitInfoBuf, FullPr, GithubInfo, Repo};
use crate::github::Changes;
use crate::version::Size;
use std::cmp::{Ordering, max};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::rc::Rc;
use tracing::trace;

/// Plans the release of the projects of `current` for the `changes` since the previous release.
pub fn build_plan(
  repo: &Repo, current: &ConfigFile, auth: &Option<Auth>, changes: &Changes, past: &mut PastCoverage
) -> Result<Plan> {
  let mut plan = PlanBuilder::create(repo, current, auth, past);

  // Consider the grouped, unsquashed commits to determine project sizing and changelogs.
  for pr in changes.groups() {
    plan.start_pr(pr)?;
    for commit in pr.included_commits() {
      plan.start_commit(commit)?;
      for file in commit.files() {
        plan.start_file(file)?;
      }
    }
    plan.finish_pr()?;
  }

  // Some projects might depend on other projects.
  plan.handle_deps()?;

  // Order the entries of each changelog: the dependencies first, by id, then the pull requests from the last discovered
  // to the first (the commits outside any pull request, discovered first, come last). Then mark the commits that an
  // earlier entry already lists as duplicates.
  plan.sort_and_dedup()?;

  Ok(plan.build())
}

struct PlanBuilder<'s> {
  /// The pull request being planned, for each current project whose files it changes: only with those commits.
  on_pr_sizes: BTreeMap<ProjectId, LoggedPr>,
  /// The pull request being planned, with all its commits, in case it changes no project.
  on_ineffective: Option<LoggedPr>,
  /// The commit being planned, and its size: none if there is no current project.
  on_commit: Option<(Rc<CommitMeta>, Size)>,
  /// Whether every current project has its size and changelog yet, as they do once a pull request is planned.
  seeded: bool,
  repo: &'s Repo,
  past: &'s mut PastCoverage,
  /// What the projects covered at the commit being planned.
  prev: Option<Rc<Coverages>>,
  current: &'s ConfigFile,
  /// The size of each project's change, and its changelog.
  incrs: BTreeMap<ProjectId, (Size, Changelog)>,
  /// The PRs that didn't apply to any project.
  ineffective: Vec<LoggedPr>,
  github_info: Option<GithubInfo>,
  chain_writes: Vec<(ProjectId, ProjectId)>,
  info: PlanInfo
}

impl<'s> PlanBuilder<'s> {
  fn create(
    repo: &'s Repo, current: &'s ConfigFile, auth: &Option<Auth>, past: &'s mut PastCoverage
  ) -> PlanBuilder<'s> {
    let github_info = repo.github_info(auth).ok();
    PlanBuilder {
      on_pr_sizes: BTreeMap::new(),
      on_ineffective: None,
      on_commit: None,
      seeded: false,
      repo,
      past,
      prev: None,
      current,
      incrs: BTreeMap::new(),
      ineffective: Vec::new(),
      github_info,
      chain_writes: Vec::new(),
      info: PlanInfo::default()
    }
  }

  pub fn start_pr(&mut self, pr: &FullPr) -> Result<()> {
    trace!(
      "planning PR {} with {}.",
      pr.number(),
      self.github_info.as_ref().map(|gh| gh.repo_name()).unwrap_or("<no gh>")
    );
    let url = self
      .github_info
      .as_ref()
      .map(|gh| format!("https://github.com/{}/{}/pull/{}", gh.owner_name(), gh.repo_name(), pr.number()));
    self.on_pr_sizes = BTreeMap::new();
    self.on_ineffective = Some(LoggedPr::capture(pr, url));
    self.on_commit = None;
    Ok(())
  }

  pub fn finish_pr(&mut self) -> Result<()> {
    trace!("planning PR done.");
    if !self.seeded {
      for project in self.current.projects() {
        self.incrs.entry(project.id().clone()).or_insert((Size::Empty, Changelog::empty()));
      }
      self.seeded = true;
    }

    // A project has the pull request only if one of its commits applies to it.
    let found = !self.on_pr_sizes.is_empty();
    for (proj_id, logged_pr) in std::mem::take(&mut self.on_pr_sizes) {
      let (size, changelog) = self.incrs.entry(proj_id).or_insert((Size::Empty, Changelog::empty()));
      if let Some(pr_size) = logged_pr.commits.iter().map(|c| c.size).max() {
        *size = max(*size, pr_size);
        changelog.add_entry(logged_pr, pr_size);
      }
    }

    let ineffective = self.on_ineffective.take().unwrap();
    if !found {
      self.ineffective.push(ineffective);
    }

    Ok(())
  }

  pub fn start_commit(&mut self, commit: &CommitInfoBuf) -> Result<()> {
    let id = commit.id();
    self.prev = Some(self.past.at(self.repo, id)?);

    let url = self
      .github_info
      .as_ref()
      .map(|gh| format!("https://github.com/{}/{}/commit/{}", gh.owner_name(), gh.repo_name(), id));
    trace!("  planning commit {} at {}.", id, url.as_deref().unwrap_or("<no url>"));

    // The size of a commit doesn't depend on the project.
    self.on_commit = None;
    if self.current.projects().is_empty() {
      return Ok(());
    }
    // The placeholders of a best guess have no files and no kind: they never apply, so they get no size, and are no
    // failed conventional commits.
    let best_guess = self.on_ineffective.as_ref().is_some_and(LoggedPr::best_guess);
    let size = if best_guess { Size::Empty } else { self.current.size_of(commit.kind())? };
    if size.is_failure() {
      self.info.add_failed_commit(commit.clone());
    }
    let meta =
      Rc::new(CommitMeta::new(id.to_string(), commit.summary().to_string(), commit.message().to_string(), url));
    if let Some(ineffective) = self.on_ineffective.as_mut() {
      ineffective.commits.push(LoggedCommit::new(meta.clone(), size));
    }
    self.on_commit = Some((meta, size));
    Ok(())
  }

  pub fn start_file(&mut self, path: &str) -> Result<()> {
    trace!("    planning file {}.", path);
    let prev = self.prev.as_ref().ok_or_else(|| bad!("No config: not on a commit"))?;
    for prev_project in prev.candidates(path) {
      let id = prev_project.id();
      if self.current.get_project(id).is_none() {
        trace!("      project {} doesn't currently exist.", id);
        continue;
      }
      trace!("      vs current project {}.", id);
      let (meta, size) = self.on_commit.as_ref().ok_or_else(|| bad!("Not on a commit"))?;
      // The commit being planned is the last one a project has.
      let logged_pr = self.on_pr_sizes.get(id);
      if logged_pr.and_then(|pr| pr.commits.last()).is_some_and(|commit| commit.is(meta)) {
        trace!("        already covered.");
      } else if prev_project.covers(path)? {
        let pr = self.on_ineffective.as_ref().ok_or_else(|| bad!("Not in a PR"))?;
        let logged_pr = self.on_pr_sizes.entry(id.clone()).or_insert_with(|| pr.without_commits());
        logged_pr.commits.push(LoggedCommit::applying(meta.clone(), *size));
        trace!("        covered.");
      } else {
        trace!("        not covered.");
      }
    }
    Ok(())
  }

  pub fn handle_deps(&mut self) -> Result<()> {
    // Use a modified Kahn's algorithm to traverse deps in order.
    let mut queue: VecDeque<ProjectId> = VecDeque::new();

    let mut dependents: BTreeMap<ProjectId, BTreeMap<ProjectId, Depends>> = BTreeMap::new();
    for project in self.current.projects() {
      for (dep_id, dep) in project.depends() {
        dependents.entry(dep_id.clone()).or_default().insert(project.id().clone(), dep.clone());
      }

      if project.depends().is_empty() {
        queue.push_back(project.id().clone());
      }
    }

    while let Some(id) = queue.pop_front() {
      let size = self.incrs.get(&id).map(|s| s.0).unwrap_or(Size::Empty);
      let depds: Option<BTreeMap<ProjectId, Depends>> = dependents.get(&id).cloned();
      if let Some(depds) = depds {
        for (depd_id, dep) in depds {
          dependents.get_mut(&id).unwrap().remove(&depd_id);
          let converted_size = dep.size().convert(size);
          if converted_size > Size::Empty {
            let (val, ch_log) = &mut self.incrs.entry(depd_id.clone()).or_insert((Size::Empty, Changelog::empty()));
            *val = max(*val, converted_size);
            let project = self.current.get_project(&id).unwrap();
            ch_log.add_dep(id.clone(), project.name());
          }

          self.chain_writes.push((id.clone(), depd_id.clone()));

          if dependents.values().all(|ds| !ds.contains_key(&depd_id)) {
            queue.push_back(depd_id);
          }
        }
      }
    }

    Ok(())
  }

  pub fn sort_and_dedup(&mut self) -> Result<()> {
    for (.., changelog) in self.incrs.values_mut() {
      changelog.entries.sort_by(|entry1, entry2| match entry1 {
        ChangelogEntry::Pr(pr1, _) => match entry2 {
          ChangelogEntry::Pr(pr2, _) => pr2.discovery_order().cmp(&pr1.discovery_order()),
          _ => Ordering::Greater
        },
        ChangelogEntry::Dep(pr_id1, _) => match entry2 {
          ChangelogEntry::Dep(pr_id2, _) => pr_id1.to_string().cmp(&pr_id2.to_string()),
          _ => Ordering::Less
        }
      });

      let mut seen_commits = HashSet::new();
      for entry in &mut changelog.entries {
        if let ChangelogEntry::Pr(pr, size) = entry {
          for commit in &mut pr.commits {
            if !seen_commits.insert(commit.oid().to_string()) {
              commit.duplicate = true;
            }
          }
          *size = pr.commits().iter().filter(|c| c.included()).map(|c| c.size).max().unwrap_or(Size::Empty);
        }
      }
    }
    Ok(())
  }

  pub fn build(self) -> Plan {
    Plan { incrs: self.incrs, ineffective: self.ineffective, chain_writes: self.chain_writes, info: self.info }
  }
}

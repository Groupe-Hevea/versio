//! The subcommands of the executable, each run on the monorepo opened at the VCS levels it needs.

use crate::config::{ConfigFile, Ident, ProjectId};
use crate::errors::{Context as _, Result};
use crate::git::{Repo, Written};
use crate::mono::{Mono, find_working_dir};
pub use crate::output::InfoShow;
use crate::output::{self, ReleaseEvent, ReleaseReport};
use crate::plan::decide::{Decided, Decision};
use crate::release::paused::{self, PAUSED_FILE};
use crate::snapshot::{ProjLine, Snapshot};
use crate::template::read_template;
use crate::vcs::{VcsLevel, VcsRange, VcsState};
use crate::version::Version;
use schemars::schema_for;
use std::fs::remove_file;
use std::path::{Path, PathBuf};

pub fn early_info() -> Result<EarlyInfo> {
  let vcs = VcsRange::detect()?.max();
  let root = find_working_dir(".".as_ref(), vcs, true)?;
  let file = ConfigFile::from_dir(&root)?;
  let project_count = file.projects().len();
  let orig_dir = std::env::current_dir()?;
  anyhow::ensure!(orig_dir.is_absolute(), "Couldn't find current working directory.");

  Ok(EarlyInfo::new(project_count, root, orig_dir))
}

pub enum Engagement {
  Dry,
  Changelog,
  Full
}

/// Environment information gathered even before we set the CLI options.
pub struct EarlyInfo {
  project_count: usize,
  working_dir: PathBuf,
  orig_dir: PathBuf
}

impl EarlyInfo {
  pub fn new(project_count: usize, working_dir: PathBuf, orig_dir: PathBuf) -> EarlyInfo {
    EarlyInfo { project_count, working_dir, orig_dir }
  }

  pub fn project_count(&self) -> usize { self.project_count }
  pub fn working_dir(&self) -> &Path { &self.working_dir }
  pub fn orig_dir(&self) -> &Path { &self.orig_dir }
}

pub fn check(pref_vcs: Option<VcsRange>, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_LOCAL, ignore_current)?;
  mono.check()?;
  output::emit("Check complete.\n")
}

pub fn get(
  pref_vcs: Option<VcsRange>, wide: bool, versonly: bool, prev: bool, ident: &Ident, ignore_current: bool
) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_LOCAL, ignore_current)?;

  if prev {
    get_using(&mono.current().previous(mono.repo())?, wide, versonly, ident)
  } else {
    get_using(mono.current(), wide, versonly, ident)
  }
}

fn get_using(snap: &Snapshot, wide: bool, versonly: bool, ident: &Ident) -> Result<()> {
  let cfg = snap.config();
  let id = cfg.resolve(ident)?;
  let line = ProjLine::from(cfg.project(&id)?, snap)?;

  output::emit(&output::projects(&[line], wide, versonly))
}

pub fn show(pref_vcs: Option<VcsRange>, wide: bool, prev: bool, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_LOCAL, ignore_current)?;

  if prev { show_using(&mono.current().previous(mono.repo())?, wide) } else { show_using(mono.current(), wide) }
}

fn show_using(snap: &Snapshot, wide: bool) -> Result<()> {
  let lines = snap.config().projects().iter().map(|p| ProjLine::from(p, snap)).collect::<Result<Vec<_>>>()?;
  output::emit(&output::projects(&lines, wide, false))
}

pub fn set(pref_vcs: Option<VcsRange>, ident: &Ident, value: &str) -> Result<()> {
  // The value ends up in tags and in the annotation of the previous release, where every command reads it back.
  Version::parse(value).context("Can't set the version")?;
  let mut mono = for_writing(pref_vcs, PREFER_NONE)?;
  let id = mono.current().config().resolve(ident)?;
  mono.set_by_id(&id, value)?;

  mono.commit(false, false)?;
  Ok(())
}

pub fn diff(pref_vcs: Option<VcsRange>, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_LOCAL_NEED_LOCAL, ignore_current)?;
  output::emit(&output::diff(&mono.diff()?))
}

pub async fn files(pref_vcs: Option<VcsRange>, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_SMART_NEED_LOCAL, ignore_current)?;
  output::emit(&output::files(&mono.keyed_files().await?))
}

pub async fn changes(pref_vcs: Option<VcsRange>, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_SMART_NEED_LOCAL, ignore_current)?;
  output::emit(&output::changes(&mono.changes().await?))
}

pub async fn plan(
  early_info: &EarlyInfo, pref_vcs: Option<VcsRange>, id: Option<&u32>, template: Option<&str>, ignore_current: bool
) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_SMART_NEED_LOCAL, ignore_current)?;
  let id = id.map(|i| ProjectId::from_id(*i));
  if let Some(id) = &id {
    mono.get_project(id)?;
  }
  let plan = mono.build_plan().await?;

  output::emit(&output::plan(&plan, &mono, id.as_ref(), template, early_info.orig_dir()).await?)
}

pub async fn template(template: &str) -> Result<()> {
  let template = read_template(template, Some(&std::env::current_dir()?), false).await?;
  output::emit(&format!("{}\n", template))
}

pub fn info(
  pref_vcs: Option<VcsRange>, ids: &[u32], names: &[String], exacts: &[String], labels: &[String], show: InfoShow,
  ignore_current: bool
) -> Result<()> {
  let ids = ids.iter().map(|i| ProjectId::from_id(*i)).collect::<Vec<_>>();
  let mono = with_opts(pref_vcs, PREFER_SMART, ignore_current)?;

  let snap = mono.current();
  let lines = snap
    .config()
    .projects()
    .iter()
    .filter(|p| {
      show.pick_all
        || ids.contains(p.id())
        || names.iter().any(|n| p.name().contains(n))
        || exacts.iter().any(|e| e == p.name())
        || p.labels().iter().any(|l| labels.iter().any(|ll| ll == l))
    })
    .map(|p| ProjLine::from(p, snap))
    .collect::<Result<Vec<_>>>()?;

  output::emit(&output::info(&lines, &show)?)
}

pub fn schema() -> Result<()> {
  let schema = schema_for!(ConfigFile);
  output::emit(&format!("{}\n", serde_json::to_string_pretty(&schema)?))
}

pub async fn release(
  pref_vcs: Option<VcsRange>, all: bool, dry: &Engagement, locktags: bool, pause: bool
) -> Result<()> {
  // Only a full release commits and tags: the others read the repository as `plan` does, without moving the local
  // tags nor the branch.
  let mut mono = match dry {
    Engagement::Full => for_writing(pref_vcs, PREFER_SMART_NEED_LOCAL)?,
    Engagement::Dry | Engagement::Changelog => with_opts(pref_vcs, PREFER_SMART_NEED_LOCAL, false)?
  };
  let plan = mono.build_plan().await?;

  if let Err((should, is)) = mono.check_branch() {
    bail!("Branch name \"{}\" doesn't match \"{}\".", is, should);
  }

  if plan.incrs().is_empty() {
    return output::emit("No release: no projects.\n");
  }

  let mut report = ReleaseReport::new(all);

  let decisions = mono.decisions(&plan)?;
  let mut final_sizes = std::collections::BTreeMap::new();
  for ((id, (_, changelog)), decided) in plan.incrs().iter().zip(decisions) {
    let proj = mono.get_project(id)?;
    let name = proj.name().to_string();

    let Decided { prev: prev_vers, curt: curt_vers, decision } = decided?;
    if let Some(released) = decision.released(&curt_vers)? {
      proj.verify_restrictions(&released)?;
    }
    let keeps_version = decision.keeps_version();
    let new_vers = match decision {
      Decision::Unchanged => {
        report.push(ReleaseEvent::NoChange { locked: false, name, prev: prev_vers, curt: curt_vers.clone() });
        curt_vers
      }
      Decision::Fail => bail!("Couldn't parse conventional commit(s): {}", plan.failed_hashes()),
      Decision::Bump { prev, target } => {
        mono.set_by_id(id, target.as_str())?;
        report.push(ReleaseEvent::Changed {
          name,
          prev: prev.to_string(),
          curt: curt_vers,
          target: target.to_string()
        });
        target.into_string()
      }
      Decision::Forward { prev, target, .. } => {
        if locktags {
          mono.lock_by_id(id, &curt_vers)?;
          report.push(ReleaseEvent::NoChange {
            locked: true,
            name,
            prev: Some(prev.to_string()),
            curt: curt_vers.clone()
          });
        } else {
          mono.forward_by_id(id, &curt_vers)?;
          report.push(ReleaseEvent::Forward {
            name,
            prev: prev.to_string(),
            curt: curt_vers.clone(),
            target: target.into_string()
          });
        }
        curt_vers
      }
      Decision::New => {
        if locktags {
          mono.lock_by_id(id, &curt_vers)?;
          report.push(ReleaseEvent::NoChange { locked: true, name, prev: prev_vers, curt: curt_vers.clone() });
        } else {
          mono.forward_by_id(id, &curt_vers)?;
          report.push(ReleaseEvent::New { name, curt: curt_vers.clone() });
        }
        curt_vers
      }
    };

    if !keeps_version && let Some(wrote) = mono.write_changelog(id, changelog, &new_vers).await? {
      report.push(ReleaseEvent::Logged { path: wrote, dry: matches!(dry, Engagement::Dry) });
    }

    final_sizes.insert(id.clone(), new_vers);
  }

  mono.write_chains(plan.chain_writes(), &final_sizes)?;

  match dry {
    Engagement::Full => {
      let committed = mono.commit(true, pause)?;
      if pause {
        report.push(ReleaseEvent::Pause);
      } else {
        if committed {
          report.push(ReleaseEvent::Commit);
        }
        report.push(ReleaseEvent::Done);
      }
    }
    Engagement::Changelog => {
      mono.write_changelogs()?;
      report.push(ReleaseEvent::WroteChangelogs);
    }
    Engagement::Dry => {
      report.push(ReleaseEvent::Dry);
    }
  }

  output::emit(&report.render())
}

pub fn resume(user_pref_vcs: Option<VcsRange>) -> Result<()> {
  let vcs = combine_vcs(user_pref_vcs, PREFER_SMART_NEED_LOCAL)?;

  let commit = paused::read()?;
  let repo = Repo::open(".", VcsState::writing(vcs.max()), commit.commit_config().clone())?;
  // A failed resume goes back to the paused state, with the paused file and the written files, so that the release
  // can be resumed again, or aborted.
  repo.push_branch_if_ahead().context("The release is still paused")?;
  let committed = commit.resume(&repo, Written::Keep).context("The release is still paused")?;
  // Only once the release is done: a failed resume can be tried again.
  remove_file(PAUSED_FILE)?;
  if committed {
    output::emit("Changes committed.\n")?;
  }
  output::emit("Release complete.\n")
}

pub fn abort() -> Result<()> {
  remove_file(PAUSED_FILE)?;
  output::emit("Release aborted. You may need to rollback your VCS \n(i.e `git checkout -- .`)\n")
}

pub fn sanity_check() -> Result<()> {
  if Path::new(PAUSED_FILE).exists() { bail!("versio is paused: use `release --resume` or `--abort`.") } else { Ok(()) }
}

/// The VCS levels of a command: unless the user chooses, it runs at up to `prefer`; it needs at least `require`.
/// Every command prefers no less than None, and accepts up to Smart.
struct Levels {
  prefer: VcsLevel,
  require: VcsLevel
}

const PREFER_NONE: Levels = Levels { prefer: VcsLevel::None, require: VcsLevel::None };
const PREFER_LOCAL: Levels = Levels { prefer: VcsLevel::Local, require: VcsLevel::None };
const PREFER_SMART: Levels = Levels { prefer: VcsLevel::Smart, require: VcsLevel::None };
const PREFER_LOCAL_NEED_LOCAL: Levels = Levels { prefer: VcsLevel::Local, require: VcsLevel::Local };
const PREFER_SMART_NEED_LOCAL: Levels = Levels { prefer: VcsLevel::Smart, require: VcsLevel::Local };

/// Opens the monorepo for a command that only reads it.
fn with_opts(user_pref_vcs: Option<VcsRange>, levels: Levels, ignore_current: bool) -> Result<Mono> {
  let vcs = combine_vcs(user_pref_vcs, levels)?;
  Mono::here(VcsState::reading(vcs.max(), ignore_current))
}

/// Opens the monorepo for a command that commits what it changes (`set` and `release`): those ignore
/// `--no-current`, as a commit needs a clean working tree, and warn that they do.
fn for_writing(user_pref_vcs: Option<VcsRange>, levels: Levels) -> Result<Mono> {
  let vcs = combine_vcs(user_pref_vcs, levels)?;
  Mono::here(VcsState::writing(vcs.max()))
}

fn combine_vcs(user_pref_vcs: Option<VcsRange>, levels: Levels) -> Result<VcsRange> {
  let pref_vcs = user_pref_vcs.unwrap_or_else(|| VcsRange::new(VcsLevel::None, levels.prefer));
  let reqd_vcs = VcsRange::new(levels.require, VcsLevel::Smart);
  VcsRange::detect_and_combine(&pref_vcs, &reqd_vcs)
}

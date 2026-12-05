//! The subcommands of the executable, each run on the monorepo opened at the VCS levels it needs.

use crate::config::{ConfigFile, Ident, ProjectId};
use crate::errors::{Context as _, Result};
use crate::git::Repo;
use crate::mono::{Mono, find_working_dir};
pub use crate::output::InfoShow;
use crate::output::{self, ReleaseEvent, ReleaseReport};
use crate::plan::decide::{Decision, decide};
use crate::release::paused::{self, PAUSED_FILE};
use crate::snapshot::{ProjLine, Snapshot};
use crate::template::read_template;
use crate::vcs::{VcsLevel, VcsRange, VcsState};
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
  println!("Check complete.");
  Ok(())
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
  let line = ProjLine::from(cfg.get_project(&id).ok_or_else(|| bad!("No such project."))?, snap)?;

  print!("{}", output::projects(&[line], wide, versonly));
  Ok(())
}

pub fn show(pref_vcs: Option<VcsRange>, wide: bool, prev: bool, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_LOCAL, ignore_current)?;

  if prev { show_using(&mono.current().previous(mono.repo())?, wide) } else { show_using(mono.current(), wide) }
}

fn show_using(snap: &Snapshot, wide: bool) -> Result<()> {
  let lines = snap.config().projects().iter().map(|p| ProjLine::from(p, snap)).collect::<Result<Vec<_>>>()?;
  print!("{}", output::projects(&lines, wide, false));
  Ok(())
}

pub fn set(pref_vcs: Option<VcsRange>, ident: &Ident, value: &str) -> Result<()> {
  let mut mono = for_writing(pref_vcs, PREFER_NONE)?;
  let id = mono.current().config().resolve(ident)?;
  mono.set_by_id(&id, value)?;

  mono.commit(false, false)?;
  Ok(())
}

pub fn diff(pref_vcs: Option<VcsRange>, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_LOCAL_NEED_LOCAL, ignore_current)?;
  print!("{}", output::diff(&mono.diff()?));
  Ok(())
}

pub async fn files(pref_vcs: Option<VcsRange>, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_SMART_NEED_LOCAL, ignore_current)?;
  print!("{}", output::files(&mono.keyed_files().await?));
  Ok(())
}

pub async fn changes(pref_vcs: Option<VcsRange>, ignore_current: bool) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_SMART_NEED_LOCAL, ignore_current)?;
  print!("{}", output::changes(&mono.changes().await?));
  Ok(())
}

pub async fn plan(
  early_info: &EarlyInfo, pref_vcs: Option<VcsRange>, id: Option<&u32>, template: Option<&str>, ignore_current: bool
) -> Result<()> {
  let mono = with_opts(pref_vcs, PREFER_SMART_NEED_LOCAL, ignore_current)?;
  let plan = mono.build_plan().await?;
  let id = id.map(|i| ProjectId::from_id(*i));

  print!("{}", output::plan(&plan, &mono, id.as_ref(), template, early_info.orig_dir()).await?);
  Ok(())
}

pub async fn template(early_info: &EarlyInfo, template: &str) -> Result<()> {
  let orig_dir = early_info.orig_dir();
  let template = read_template(template, Some(orig_dir), false).await?;
  println!("{}", template);
  Ok(())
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

  print!("{}", output::info(&lines, &show)?);
  Ok(())
}

pub fn schema() -> Result<()> {
  let schema = schema_for!(ConfigFile);
  println!("{}", serde_json::to_string_pretty(&schema)?);
  Ok(())
}

pub async fn release(
  pref_vcs: Option<VcsRange>, all: bool, dry: &Engagement, locktags: bool, pause: bool
) -> Result<()> {
  let mut mono = for_writing(pref_vcs, PREFER_SMART_NEED_LOCAL)?;
  let plan = mono.build_plan().await?;

  if let Err((should, is)) = mono.check_branch() {
    bail!("Branch name \"{}\" doesn't match \"{}\".", is, should);
  }

  if plan.incrs().is_empty() {
    println!("No release: no projects.");
    return Ok(());
  }

  let mut report = ReleaseReport::new(all);

  // The previous config borrows the monorepo, which the loop below alters: read the previous versions first, and
  // raise their errors in the loop, in the same order as the current versions' errors.
  let prev_versions: Vec<_> = {
    let prev = mono.current().previous(mono.repo())?;
    plan
      .incrs()
      .keys()
      .map(|id| prev.get_value(id).with_context(|| format!("Unable to find prev {} value.", id)))
      .collect()
  };

  let mut final_sizes = std::collections::BTreeMap::new();
  for ((id, (size, changelog)), prev_vers) in plan.incrs().iter().zip(prev_versions) {
    let proj = mono.get_project(id)?;
    let name = proj.name().to_string();

    let curt_vers = mono
      .current()
      .get_value(id)
      .with_context(|| format!("Unable to find project {} value.", id))?
      .ok_or_else(|| bad!("No such project {}.", id))?;
    let prev_vers = prev_vers?;
    let decision = decide(*size, prev_vers.as_deref(), &curt_vers)?;
    if let Some(released) = decision.released(&curt_vers)? {
      proj.verify_restrictions(&released)?;
    }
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

    if let Some(wrote) = mono.write_changelog(id, changelog, &new_vers).await? {
      report.push(ReleaseEvent::Logged(wrote));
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

  print!("{}", report.render());
  Ok(())
}

pub fn resume(user_pref_vcs: Option<VcsRange>) -> Result<()> {
  let vcs = combine_vcs(user_pref_vcs, PREFER_SMART_NEED_LOCAL)?;

  let mut commit = paused::read()?;
  // We must remove the pausefile before resuming, or else it will be committed.
  remove_file(PAUSED_FILE)?;
  let repo = Repo::open(".", VcsState::new(vcs.max(), false), commit.commit_config().clone())?;
  if commit.resume(&repo)? {
    println!("Changes committed.");
  }
  println!("Release complete.");
  Ok(())
}

pub fn abort() -> Result<()> {
  remove_file(PAUSED_FILE)?;
  println!("Release aborted. You may need to rollback your VCS \n(i.e `git checkout -- .`)");
  Ok(())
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

fn with_opts(user_pref_vcs: Option<VcsRange>, levels: Levels, ignore_current: bool) -> Result<Mono> {
  let vcs = combine_vcs(user_pref_vcs, levels)?;
  Mono::here(VcsState::new(vcs.max(), ignore_current))
}

/// Opens the monorepo for a command that commits what it changes (`set` and `release`): those ignore
/// `--no-current`, as a commit needs a clean working tree.
fn for_writing(user_pref_vcs: Option<VcsRange>, levels: Levels) -> Result<Mono> {
  with_opts(user_pref_vcs, levels, false)
}

fn combine_vcs(user_pref_vcs: Option<VcsRange>, levels: Levels) -> Result<VcsRange> {
  let pref_vcs = user_pref_vcs.unwrap_or_else(|| VcsRange::new(VcsLevel::None, levels.prefer));
  let reqd_vcs = VcsRange::new(levels.require, VcsLevel::Smart);
  VcsRange::detect_and_combine(&pref_vcs, &reqd_vcs)
}

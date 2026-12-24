//! What the commands show: each renderer returns the text that its command prints.

use crate::analyze::Analysis;
use crate::config::ProjectId;
use crate::errors::{ClosedOutput, Result};
use crate::github::Changes;
use crate::mono::Mono;
use crate::plan::decide::{Decided, Decision};
use crate::plan::model::{ChangelogEntry, LoggedCommit, Plan};
use crate::snapshot::ProjLine;
use crate::template::{construct_changelog_html, read_template};
use crate::version::Version;
use serde_json::json;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// Writes `text` to the standard output. Unlike `print!`, which panics when the reader has gone away, this fails with
/// `ClosedOutput` then.
pub fn emit(text: &str) -> Result<()> {
  let mut out = std::io::stdout().lock();
  match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
    Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Err(ClosedOutput.into()),
    written => Ok(written?)
  }
}

/// Which projects `info` picks, and which of their fields it shows.
#[derive(Default)]
pub struct InfoShow {
  pub pick_all: bool,
  pub show_id: bool,
  pub show_root: bool,
  pub show_name: bool,
  pub show_tag_prefix: bool,
  pub show_full_version: bool,
  pub show_version: bool
}

/// The versions of the projects, as `show` and `get` print them.
pub fn projects(lines: &[ProjLine], wide: bool, vers_only: bool) -> String {
  let name_width = lines.iter().map(|l| l.name.len()).max().unwrap_or(0);
  let id_width = lines.iter().map(|l| l.id.to_string().len()).max().unwrap_or(0);
  let mut out = String::new();
  for line in lines {
    if vers_only {
      writeln!(out, "{}", line.version).unwrap();
    } else if wide {
      writeln!(out, "{:>id_width$}. {:name_width$} : {}", line.id.to_string(), line.name, line.version).unwrap();
    } else {
      writeln!(out, "{:width$} : {}", line.name, line.version, width = name_width).unwrap();
    }
  }
  out
}

/// The JSON array of the fields `show` picks of each project.
pub fn info(lines: &[ProjLine], show: &InfoShow) -> Result<String> {
  let val = json!(
    lines
      .iter()
      .map(|line| {
        let root = line.root.as_deref().unwrap_or(".");
        let mut val = json!({});
        if show.show_name {
          val["name"] = json!(line.name);
        }
        if show.show_root {
          val["root"] = json!(root);
        }
        if show.show_id {
          val["id"] = json!(line.id);
        }
        if show.show_full_version {
          val["full_version"] = json!(line.full_version);
        }
        if show.show_tag_prefix {
          val["tag_prefix"] = json!(line.tag_prefix);
        }
        if show.show_version {
          val["version"] = json!(line.version);
        }
        val
      })
      .collect::<Vec<_>>()
  );
  Ok(format!("{}\n", serde_json::to_string(&val)?))
}

pub fn diff(analysis: &Analysis) -> String {
  let mut out = String::new();
  if !analysis.older().is_empty() {
    writeln!(out, "Removed projects:").unwrap();
    for mark in analysis.older() {
      writeln!(out, "  {} : {}", mark.name(), mark.mark()).unwrap();
    }
  }

  if !analysis.newer().is_empty() {
    writeln!(out, "New projects:").unwrap();
    for mark in analysis.newer() {
      writeln!(out, "  {} : {}", mark.name(), mark.mark()).unwrap();
    }
  }

  if analysis.changes().iter().any(|c| c.value().is_some()) {
    writeln!(out, "Changed versions:").unwrap();
    for change in analysis.changes().iter().filter(|c| c.value().is_some()) {
      write!(out, "  {}", change.new_mark().name()).unwrap();

      if let Some((o, _)) = change.name().as_ref() {
        write!(out, " (was \"{}\")", o).unwrap();
      }
      if let Some((o, n)) = change.value().as_ref() {
        writeln!(out, " : {} -> {}", o, n).unwrap();
      } else {
        writeln!(out, " : {}", change.new_mark().mark()).unwrap();
      }
    }
  }

  if analysis.changes().iter().any(|c| c.value().is_none()) {
    writeln!(out, "Unchanged versions:").unwrap();
    for change in analysis.changes().iter().filter(|c| c.value().is_none()) {
      write!(out, "  {}", change.new_mark().name()).unwrap();

      if let Some((o, _)) = change.name().as_ref() {
        write!(out, " (was \"{}\")", o).unwrap();
      }
      writeln!(out, " : {}", change.new_mark().mark()).unwrap();
    }
  }
  out
}

/// The files changed by the pull requests, each with the kind of its commit.
pub fn files(files: &[(String, String)]) -> String {
  files.iter().map(|(key, path)| format!("{} : {}\n", key, path)).collect()
}

pub fn changes(changes: &Changes) -> String {
  let mut out = String::new();
  writeln!(out, "\ngroups:").unwrap();
  for g in changes.groups() {
    let head_oid = g.head_oid().as_ref().map(|o| o.to_string()).unwrap_or_else(|| "<not found>".to_string());
    writeln!(out, "  {}: {} ({} -> {})", g.number(), g.head_ref(), g.base(), head_oid).unwrap();
    writeln!(out, "    commits:").unwrap();
    for cmt in g.commits() {
      writeln!(out, "      {}", cmt.id()).unwrap();
    }
    writeln!(out, "    excludes:").unwrap();
    for cmt in g.excludes() {
      writeln!(out, "      {}", cmt).unwrap();
    }
  }

  writeln!(out, "\ncommits:").unwrap();
  for oid in changes.commits() {
    writeln!(out, "  {}", oid).unwrap();
  }
  out
}

/// The plan of each project (only `id` if given), or the changelog of the first one through `template`.
pub async fn plan(
  plan: &Plan, mono: &Mono, id: Option<&ProjectId>, template: Option<&str>, orig_dir: &Path
) -> Result<String> {
  match template {
    // Only what the template makes: it may be meant for a machine to read, as the JSON one is.
    Some(template) => template_plan(plan, mono, id, template, orig_dir).await,
    None => {
      let mut out = plan_incrs(plan, mono, id)?;
      plan_ineffective(&mut out, plan);
      Ok(out)
    }
  }
}

fn plan_incrs(plan: &Plan, mono: &Mono, only: Option<&ProjectId>) -> Result<String> {
  if plan.incrs().is_empty() {
    return Ok("(No projects)\n".to_string());
  }

  let decisions = mono.decisions(plan)?;

  let mut out = String::new();
  for ((id, (size, changelog)), decided) in plan.incrs().iter().zip(decisions) {
    if let Some(only) = only
      && id != only
    {
      continue;
    }

    let curt_proj = mono.get_project(id)?;
    writeln!(out, "{} : {}", curt_proj.name(), size).unwrap();

    let Decided { curt: curt_vers, decision, .. } = decided?;
    if decision == Decision::Fail {
      writeln!(out, "  ! Non-parseable conventional commits: {}", plan.failed_hashes()).unwrap();
    }
    if let Some(released) = decision.released(&curt_vers)?
      && curt_proj.verify_restrictions(&released).is_err()
    {
      writeln!(out, "  ! Illegal size change for restricted project {}.", curt_proj.id()).unwrap();
    }

    for entry in changelog.entries() {
      match entry {
        ChangelogEntry::Pr(pr, size) => {
          if !pr.commits().iter().any(|c| c.included()) {
            continue;
          }
          if pr.number() == 0 {
            // "PR zero" is the top-level set of commits.
            writeln!(out, "  Other commits : {}", size).unwrap();
          } else {
            writeln!(out, "  PR {} : {}", pr.number(), size).unwrap();
          }
          plan_commits(&mut out, pr.commits().iter().filter(|c| c.included()));
        }
        ChangelogEntry::Dep(proj_id, proj_name) => {
          writeln!(out, "  Depends on: {} ({})", proj_name, proj_id).unwrap();
        }
      }
    }
  }

  Ok(out)
}

/// The pull requests that apply to no project, with all their commits.
fn plan_ineffective(out: &mut String, plan: &Plan) {
  for pr in plan.ineffective() {
    if pr.commits().is_empty() {
      continue;
    }
    if pr.best_guess() {
      // Its commits are placeholders, with no size nor message.
      writeln!(out, "  PR {} (branch gone): best guess", pr.number()).unwrap();
      for c in pr.commits() {
        writeln!(out, "      commit {} (unknown)", &c.oid()[.. 7]).unwrap();
      }
      continue;
    }
    if pr.number() == 0 {
      writeln!(out, "  Unapplied commits").unwrap();
    } else {
      writeln!(out, "  Unapplied PR {}", pr.number()).unwrap();
    }
    plan_commits(out, pr.commits().iter());
  }
}

/// Commits of a pull request, each with its size, and whether it applies or an earlier entry lists it already.
fn plan_commits<'c>(out: &mut String, commits: impl Iterator<Item = &'c LoggedCommit>) {
  for c in commits {
    let symbol = if c.duplicate() {
      "."
    } else if c.applies() {
      "*"
    } else {
      " "
    };
    writeln!(out, "    {} commit {} ({}) : {}", symbol, &c.oid()[.. 7], c.size(), c.message().trim()).unwrap();
  }
}

async fn template_plan(
  plan: &Plan, mono: &Mono, only: Option<&ProjectId>, template: &str, orig_dir: &Path
) -> Result<String> {
  let template = read_template(template, Some(orig_dir), false).await?;

  let decisions = mono.decisions(plan)?;

  for ((id, (_, changelog)), decided) in plan.incrs().iter().zip(decisions) {
    if let Some(only) = only
      && id != only
    {
      continue;
    }

    // The changelog of the version that the release would write it for.
    let Decided { curt: curt_vers, decision, .. } = decided?;
    let new_vers = decision.released(&curt_vers)?.map(Version::into_string).unwrap_or(curt_vers);

    let proj = mono.get_project(id)?;
    let proj = ProjLine::from_version(proj, new_vers);

    let html = construct_changelog_html(changelog, proj, "".to_string(), template)?;
    return Ok(format!("{}\n", html));
  }

  Ok(String::new())
}

/// What a release did, in order.
pub struct ReleaseReport {
  /// Whether to show the projects that the release leaves unchanged.
  show_all: bool,
  events: Vec<ReleaseEvent>
}

pub enum ReleaseEvent {
  /// A changelog was written, or would have been by a release that isn't `dry`.
  Logged {
    path: PathBuf,
    dry: bool
  },
  /// The project is bumped from `prev` to `target`, though its version was `curt`.
  Changed {
    name: String,
    prev: String,
    curt: String,
    target: String
  },
  /// The project is already at or past its `target`: it keeps `curt` and is tagged.
  Forward {
    name: String,
    prev: String,
    curt: String,
    target: String
  },
  /// The project isn't released, or its tags are locked.
  NoChange {
    locked: bool,
    name: String,
    prev: Option<String>,
    curt: String
  },
  /// The project had no previous version.
  New {
    name: String,
    curt: String
  },
  Commit,
  Pause,
  Dry,
  WroteChangelogs,
  Done
}

impl ReleaseReport {
  pub fn new(show_all: bool) -> ReleaseReport { ReleaseReport { show_all, events: Vec::new() } }

  pub fn push(&mut self, event: ReleaseEvent) { self.events.push(event); }

  pub fn render(&self) -> String {
    let mut out = String::new();
    for event in &self.events {
      self.render_event(&mut out, event);
    }
    out
  }

  fn render_event(&self, out: &mut String, event: &ReleaseEvent) {
    let all = self.show_all;
    match event {
      ReleaseEvent::Logged { path, dry } => {
        let wrote = if *dry { "Would write" } else { "Wrote" };
        writeln!(out, "{} changelog at {}.", wrote, path.to_string_lossy()).unwrap()
      }
      ReleaseEvent::Done => writeln!(out, "Release complete.").unwrap(),
      ReleaseEvent::Commit => writeln!(out, "Changes committed.").unwrap(),
      ReleaseEvent::Pause => writeln!(out, "Paused for commit: use --resume to continue.").unwrap(),
      ReleaseEvent::Dry => writeln!(out, "Dry run: no actual changes.").unwrap(),
      ReleaseEvent::WroteChangelogs => writeln!(out, "Changelogs only: only changelogs written.").unwrap(),
      ReleaseEvent::Changed { name, prev, curt, target } => {
        if prev == curt {
          writeln!(out, "  {} : {} -> {}", name, prev, target).unwrap();
        } else {
          writeln!(out, "  {} : {} -> {} instead of {}", name, prev, target, curt).unwrap();
        }
      }
      ReleaseEvent::NoChange { locked, name, prev, curt } if all => {
        let lockmsg = if *locked { " (locked)" } else { "" };
        if let Some(prev) = prev {
          if prev == curt {
            writeln!(out, "  {} : untouched at {}{}", name, curt, lockmsg).unwrap();
          } else {
            writeln!(out, "  {} : untouched: {} -> {}{}", name, prev, curt, lockmsg).unwrap();
          }
        } else {
          writeln!(out, "  {} : untouched non-existent at {}{}", name, curt, lockmsg).unwrap();
        }
      }
      ReleaseEvent::Forward { name, prev, curt, target } if all => {
        if prev == curt {
          writeln!(out, "  {} : no change to {}", name, curt).unwrap();
        } else if curt == target {
          writeln!(out, "  {} : no change: already {} -> {}", name, prev, curt).unwrap();
        } else {
          writeln!(out, "  {} : no change: {} -> {} exceeds {}", name, prev, curt, target).unwrap();
        }
      }
      ReleaseEvent::New { name, curt } if all => writeln!(out, "  {} : no change: {} is new", name, curt).unwrap(),
      ReleaseEvent::NoChange { .. } | ReleaseEvent::Forward { .. } | ReleaseEvent::New { .. } => ()
    }
  }
}

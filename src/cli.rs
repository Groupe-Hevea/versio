//! The command-line options of the executable, and the command they run.

use crate::commands::*;
use crate::config::Ident;
use crate::errors::Result;
use crate::init::init;
use crate::vcs::{VcsLevel, VcsRange};
use clap::error::ErrorKind;
use clap::{ArgGroup, CommandFactory, Parser, Subcommand, ValueEnum};

#[derive(Parser, Debug)]
#[clap(author, version, about, long_about = None)]
struct Cli {
  /// The VCS level
  #[arg(short = 'l', long, value_enum, conflicts_with_all = ["vcs_level_min", "vcs_level_max"])]
  vcs_level: Option<VcsLevelArg>,

  /// The minimum VCS level
  #[arg(short = 'm', long, value_enum, requires = "vcs_level_max")]
  vcs_level_min: Option<VcsLevelBound>,

  /// The maximum VCS level
  #[arg(short = 'x', long, value_enum, requires = "vcs_level_min")]
  vcs_level_max: Option<VcsLevelBound>,

  /// Ignore local repo changes
  #[arg(short = 'c', long)]
  no_current: bool,

  #[command(subcommand)]
  command: Commands
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Ord, PartialOrd, ValueEnum)]
enum VcsLevelArg {
  Auto,
  Max,
  None,
  Local,
  Remote,
  Smart
}

impl VcsLevelArg {
  fn to_vcs_range(self) -> Option<VcsRange> {
    match self {
      Self::Auto => None,
      Self::Max => Some(VcsRange::full()),
      Self::None => Some(VcsRange::exact(VcsLevel::None)),
      Self::Local => Some(VcsRange::exact(VcsLevel::Local)),
      Self::Remote => Some(VcsRange::exact(VcsLevel::Remote)),
      Self::Smart => Some(VcsRange::exact(VcsLevel::Smart))
    }
  }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Ord, PartialOrd, ValueEnum)]
enum VcsLevelBound {
  None,
  Local,
  Remote,
  Smart
}

impl VcsLevelBound {
  fn to_vcs_level(self) -> VcsLevel {
    match self {
      Self::None => VcsLevel::None,
      Self::Local => VcsLevel::Local,
      Self::Remote => VcsLevel::Remote,
      Self::Smart => VcsLevel::Smart
    }
  }
}

#[derive(Debug, Subcommand)]
enum Commands {
  /// Check current config
  Check {},

  /// Show all versions
  Show {
    /// Whether to show prev version
    #[arg(short, long)]
    prev: bool,

    /// Wide output shows IDs
    #[arg(short, long)]
    wide: bool
  },

  /// Get one or more versions
  #[command(group(ArgGroup::new("ident").args(["name", "id", "exact"]),))]
  Get {
    /// Whether to show prev versions
    #[arg(short, long)]
    prev: bool,

    /// Only show the version number
    #[arg(short, long)]
    version_only: bool,

    /// Wide output shows IDs
    #[arg(short, long)]
    wide: bool,

    /// The name to get.
    #[arg(short, long)]
    name: Option<String>,

    /// The exact name to get.
    #[arg(short, long)]
    exact: Option<String>,

    /// The ID to get.
    #[arg(short, long)]
    id: Option<u32>
  },

  /// Set a version.
  #[command(group(ArgGroup::new("ident").args(["name", "id", "exact"]),))]
  Set {
    /// The name to set.
    #[arg(short, long)]
    name: Option<String>,

    /// The ID to set.
    #[arg(short, long)]
    id: Option<u32>,

    /// The exact name to set.
    #[arg(short, long)]
    exact: Option<String>,

    /// The new value
    #[arg(short, long)]
    value: String
  },

  /// View changes from previous
  Diff {},

  /// Stream changed files
  Files {},

  /// Find versions that need to change
  Plan {
    /// The changelog template to format with
    #[arg(short, long)]
    template: Option<String>,

    /// Plan only a single project
    #[arg(short, long)]
    id: Option<u32>
  },

  /// Change and commit version numbers
  #[command(group(ArgGroup::new("partial").args(["resume", "abort"]),))]
  Release {
    /// Also show unchanged versions
    #[arg(short = 'a', long)]
    show_all: bool,

    /// Pause the release
    #[arg(short, long, value_enum)]
    pause: Option<PauseStage>,

    /// Resume after pausing
    #[arg(long)]
    resume: bool,

    /// Abort after pausing
    #[arg(long)]
    abort: bool,

    #[arg(short, long, conflicts_with_all = ["pause", "resume", "abort", "changelog_only"])]
    dry_run: bool,

    #[arg(short, long, conflicts_with_all = ["pause", "resume", "abort"])]
    changelog_only: bool,

    #[arg(short, long, conflicts_with_all = ["pause", "resume", "abort"])]
    lock_tags: bool
  },

  /// Print true changes
  Changes {},

  /// Search for projects and write a config
  Init {
    /// Max descent to search
    #[arg(short = 'd', long, default_value_t = 5)]
    max_depth: u16
  },

  /// Print info about projects
  Info {
    /// Info on a project ID
    #[arg(short, long)]
    id: Vec<u32>,

    /// Info on a project name
    #[arg(short, long)]
    name: Vec<String>,

    /// Info on an exact project name
    #[arg(short, long)]
    exact: Vec<String>,

    /// Info on a labeled project
    #[arg(short, long)]
    label: Vec<String>,

    /// Info on all projects
    #[arg(short, long)]
    all: bool,

    /// Show all fields
    #[arg(short = 'A', long)]
    show_all: bool,

    /// Show the project(s) root
    #[arg(short = 'R', long)]
    show_root: bool,

    /// Show the project(s) name
    #[arg(short = 'N', long)]
    show_name: bool,

    /// Show the project(s) ID
    #[arg(short = 'I', long)]
    show_id: bool,

    /// Show the project(s) full version with tag prefix
    #[arg(short = 'F', long)]
    show_full_version: bool,

    /// Show the project(s) version
    #[arg(short = 'V', long)]
    show_version: bool,

    /// Show the project(s) tag prefix
    #[arg(short = 'T', long)]
    show_tag_prefix: bool
  },

  /// Output a changelog template
  Template {
    /// The changelog template to output
    #[arg(short, long)]
    template: String
  },

  /// Output a JSON schema for the config file
  Schema {}
}

impl Commands {
  /// The name of a command that commits what it changes.
  fn commits(&self) -> Option<&'static str> {
    match self {
      Self::Set { .. } => Some("set"),
      Self::Release { .. } => Some("release"),
      _ => None
    }
  }

  fn requires_sanity(&self) -> bool {
    match self {
      Self::Release { abort, resume, .. } => !*abort && !*resume,
      _ => true
    }
  }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Ord, PartialOrd, ValueEnum)]
enum PauseStage {
  Commit
}

/// Runs the command of the command line from the root of the projects.
pub async fn run() -> Result<()> {
  let cli = Cli::parse();
  // These don't depend on the projects: they work without a config, or with one that needs them to be repaired.
  match &cli.command {
    Commands::Schema {} => return schema(),
    Commands::Template { template: t } => return template(t).await,
    _ => {}
  }

  let info = early_info()?;
  std::env::set_current_dir(info.working_dir())?;
  execute(cli, &info).await
}

async fn execute(cli: Cli, early_info: &EarlyInfo) -> Result<()> {
  let id_required = early_info.project_count() != 1;
  verify_cli(&cli, id_required);

  if cli.command.requires_sanity() {
    sanity_check()?;
  }

  let pref_vcs = parse_vcs(&cli);
  let no_current = cli.no_current;
  if no_current && let Some(name) = cli.command.commits() {
    eprintln!("Warning: `{}` ignores --no-current: it commits, so it needs a clean working tree.", name);
  }

  match &cli.command {
    Commands::Check {} => check(pref_vcs, no_current)?,
    Commands::Get { prev, version_only, wide, name, exact, id } => {
      get(pref_vcs, *wide, *version_only, *prev, &ident(id, name, exact), no_current)?
    }
    Commands::Show { prev, wide } => show(pref_vcs, *wide, *prev, no_current)?,
    Commands::Set { name, exact, id, value } => set(pref_vcs, &ident(id, name, exact), value)?,
    Commands::Diff {} => diff(pref_vcs, no_current)?,
    Commands::Files {} => files(pref_vcs, no_current).await?,
    Commands::Changes {} => changes(pref_vcs, no_current).await?,
    Commands::Plan { template, id } => plan(early_info, pref_vcs, id.as_ref(), template.as_deref(), no_current).await?,
    Commands::Release { abort: a, .. } if *a => abort()?,
    Commands::Release { resume: r, .. } if *r => resume(pref_vcs)?,
    Commands::Release { show_all, pause, dry_run, changelog_only, lock_tags, .. } => {
      let dry = if *dry_run {
        Engagement::Dry
      } else if *changelog_only {
        Engagement::Changelog
      } else {
        Engagement::Full
      };

      release(pref_vcs, *show_all, &dry, *lock_tags, pause.is_some()).await?
    }
    Commands::Init { max_depth } => init(*max_depth)?,
    Commands::Info {
      id,
      name,
      exact,
      label,
      all,
      show_all,
      show_root,
      show_name,
      show_id,
      show_full_version,
      show_version,
      show_tag_prefix
    } => {
      let show = InfoShow {
        pick_all: *all,
        show_name: *show_name || *show_all,
        show_root: *show_root || *show_all,
        show_id: *show_id || *show_all,
        show_full_version: *show_full_version || *show_all,
        show_version: *show_version || *show_all,
        show_tag_prefix: *show_tag_prefix || *show_all
      };

      info(pref_vcs, id, name, exact, label, show, no_current)?
    }
    Commands::Template { .. } | Commands::Schema {} => unreachable!("run before the config is read")
  }

  Ok(())
}

/// Exits with a usage error, as clap does for the errors it finds itself.
fn fail(msg: &str) -> ! { Cli::command().error(ErrorKind::ValueValidation, msg).exit() }

/// Checks what depends on the config: the conflicts between options are declared to clap.
fn verify_cli(cli: &Cli, id_required: bool) {
  if let Commands::Get { name, id, exact, .. } = &cli.command {
    let is_idented = name.is_some() || id.is_some() || exact.is_some();
    if !is_idented && id_required {
      fail("Name or ID required for multi-project config.");
    }
  }

  if let Commands::Set { name, id, exact, .. } = &cli.command {
    let is_idented = name.is_some() || id.is_some() || exact.is_some();
    if !is_idented && id_required {
      fail("Name or ID required for multi-project config.");
    }
  }

  if let Commands::Plan { id, template } = &cli.command
    && template.is_some()
    && id.is_none()
    && id_required
  {
    fail("Choose an ID for template plan.");
  }
}

/// The project that the options name: clap lets at most one of them through.
fn ident(id: &Option<u32>, name: &Option<String>, exact: &Option<String>) -> Ident {
  match (id, name, exact) {
    (Some(id), ..) => Ident::Id(*id),
    (None, Some(name), _) => Ident::Partial(name.clone()),
    (None, None, Some(exact)) => Ident::Exact(exact.clone()),
    (None, None, None) => Ident::Solo
  }
}

fn parse_vcs(cli: &Cli) -> Option<VcsRange> {
  if let Some(vcs_level) = &cli.vcs_level {
    vcs_level.to_vcs_range()
  } else if let Some(vcs_min) = &cli.vcs_level_min {
    let vcs_max = cli.vcs_level_max.as_ref().unwrap();
    Some(VcsRange::new(vcs_min.to_vcs_level(), vcs_max.to_vcs_level()))
  } else {
    None
  }
}

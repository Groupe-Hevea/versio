//! Simple implementation of the `init` command.

use crate::config::CONFIG_FILENAME;
use crate::errors::{Context as _, Error, Result};
use crate::mark::Mark;
use crate::scan::{JsonScanner, Scanner, TomlScanner, XmlScanner, find_reg_data};
use ignore::WalkBuilder;
use path_slash::PathExt;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;

pub fn init(max_depth: u16) -> Result<()> {
  if Path::new(CONFIG_FILENAME).exists() {
    bail!("Versio is already initialized.");
  }

  // Sorted: the ids of the projects follow the order of the walk.
  let walk = WalkBuilder::new("./").max_depth(Some(max_depth as usize)).sort_by_file_name(OsStr::cmp).build();
  let mut projs: Vec<_> = walk
    .filter_map(|r| r.map_err(Error::from).and_then(|e| find_project(e.file_name(), e.path())).transpose())
    .collect::<Result<_>>()?;
  name_uniquely(&mut projs);

  if projs.is_empty() {
    crate::output::emit("No projects found.\n")?;
  }
  write_yaml(&projs)?;
  append_ignore()?;
  Ok(())
}

/// The project of `file`, if it is a manifest. One that can't be read as such (a test fixture, say, or a package that
/// has its version from elsewhere) is left out with a warning, rather than stopping there or breaking the config.
fn find_project(name: &OsStr, file: &Path) -> Result<Option<ProjSummary>> {
  let Some(fname) = name.to_str() else { return Ok(None) };
  Ok(read_project(fname, file).unwrap_or_else(|e| {
    warn(&format!("Skipping \"{}\": {:#}.", file.to_slash_lossy(), e));
    None
  }))
}

/// Not a log, which is off by default: the config that init writes needs a look.
fn warn(message: &str) {
  eprintln!("Warning: {}", message);
}

/// Checks that a manifest has a version where the config is to look for it.
fn check_version(found: Result<Mark>) -> Result<()> {
  found.and_then(|mark| mark.validate_version()).context("no version found")
}

fn read_project(fname: &str, file: &Path) -> Result<Option<ProjSummary>> {
  if fname == "package.json" {
    let data = std::fs::read_to_string(file)?;
    check_version(JsonScanner::new("version").find(&data))?;
    let dir = file.parent().unwrap();
    // The name of a private package is optional.
    let name = JsonScanner::new("name").find(&data).map_or_else(|_| dir_name(dir), |mark| mark.value().to_string());
    let mut proj = ProjSummary::new_file(name, dir.to_slash_lossy(), "package.json", "json", "version", &["npm"]);
    proj.hook("post_write", "npm install --package-lock-only");
    return Ok(Some(proj));
  }

  if fname == "Cargo.toml" {
    let data = std::fs::read_to_string(file)?;
    // The root of a workspace may have no package, so no version: its members are the projects.
    if !data.parse::<toml::Table>()?.contains_key("package") {
      return Ok(None);
    }
    check_version(TomlScanner::new("package.version").find(&data))?;
    let name = TomlScanner::new("package.name").find(&data).context("no name found")?.value().to_string();
    let dir = file.parent().unwrap();
    let mut proj =
      ProjSummary::new_file(name, dir.to_slash_lossy(), "Cargo.toml", "toml", "package.version", &["cargo"]);
    proj.hook("post_write", "cargo update --workspace");
    return Ok(Some(proj));
  }

  if fname == "go.mod" {
    let dir = file.parent().unwrap();
    // The parent of the top (`.`) is empty, which would name the top again.
    let is_subdir = dir.parent().is_some_and(|parent| !parent.as_os_str().is_empty() && parent.join("go.mod").exists());
    if !is_subdir {
      return Ok(Some(ProjSummary::new_tags(dir_name(dir), dir.to_slash_lossy(), true, &["go"])));
    }
  }

  if fname == "pom.xml" {
    check_version(XmlScanner::new("project.version").find(&std::fs::read_to_string(file)?))?;
    let name = extract_name(file, |d| XmlScanner::new("project.artifactId").find(&d))?;
    let dir = file.parent().unwrap().to_slash_lossy();
    return Ok(Some(ProjSummary::new_file(name, dir, "pom.xml", "xml", "project.version", &["mvn"])));
  }

  if fname == "setup.py" {
    let name_reg = r#"name *= *['"]([^'"]*)['"]"#;
    let version_reg = r#"version *= *['"](\d+\.\d+\.\d+)['"]"#;
    check_version(find_reg_data(&std::fs::read_to_string(file)?, version_reg))?;
    let name = extract_name(file, |d| find_reg_data(&d, name_reg))?;
    let dir = file.parent().unwrap().to_slash_lossy();
    return Ok(Some(ProjSummary::new_file(name, dir, "setup.py", "pattern", version_reg, &["pip"])));
  }

  if file.is_dir()
    && file
      .read_dir()?
      .filter_map(|e| e.ok().and_then(|e| e.file_name().into_string().ok()))
      .any(|n| n.ends_with(".tf"))
  {
    return Ok(Some(ProjSummary::new_tags("terraform", file.to_slash_lossy(), false, &["terraform"])));
  }

  if fname == "Dockerfile" {
    let dir = file.parent().unwrap();
    return Ok(Some(ProjSummary::new_tags("docker", dir.to_slash_lossy(), false, &["docker"])));
  }

  if let Some(ps) = add_gemspec(fname, file)? {
    return Ok(Some(ps));
  }

  Ok(None)
}

/// The name of a directory, for a project whose manifest gives it none.
fn dir_name(dir: &Path) -> String { dir.file_name().and_then(|n| n.to_str()).unwrap_or("project").to_string() }

fn add_gemspec(fname: &str, file: &Path) -> Result<Option<ProjSummary>> {
  let spec_suffix = ".gemspec";
  if let Some(fname_pref) = fname.strip_suffix(spec_suffix) {
    let name_reg = r#"spec\.name *= *['"]([^'"]*)['"]"#;
    let version_reg = r"spec\.version *= *(\S*)";
    let name = extract_name(file, |d| find_reg_data(&d, name_reg))?;
    let mut vers =
      find_reg_data(&std::fs::read_to_string(file)?, version_reg).context("no version found")?.value().to_string();
    let dir = file.parent().unwrap();
    let dirn = dir.to_slash_lossy();

    if (vers.starts_with('"') && vers.ends_with('"')) || (vers.starts_with('\'') && vers.ends_with('\'')) {
      vers = vers[1 .. vers.len() - 1].to_string();
    }

    if Mark::new(vers.clone(), 0).validate_version().is_ok() {
      // Sometimes, the version is in the specfile.
      let version_reg = r#"spec\.version *= *['"](\d+\.\d+\.\d+)['"]"#;
      return Ok(Some(ProjSummary::new_file(name, dirn, fname, "pattern", version_reg, &["gem"])));
    } else if vers.ends_with("::VERSION") {
      // But other times, the version is in the gem itself i.e. 'MyGem::VERSION'. Search the standard place.
      let vers_file = Path::new("lib").join(fname_pref).join("version.rb");
      if dir.join(&vers_file).exists() {
        let version_reg = r#"VERSION *= *['"](\d+\.\d+\.\d+)['"]"#;
        let vfn = vers_file.to_slash_lossy();
        return Ok(Some(ProjSummary::new_file(name, dirn, vfn, "pattern", version_reg, &["gem"])));
      } else {
        warn(&format!(
          "Couldn't find VERSION file \"{}\". Please edit the .versio.yaml file.",
          vers_file.to_slash_lossy()
        ));
        return Ok(Some(ProjSummary::new_file(name, dirn, "EDIT_ME", "pattern", "EDIT_ME", &["gem"])));
      }
    } else {
      // Still other times, it's too tough to find.
      warn(&format!("Couldn't find version in \"{}\" from \"{}\". Please edit the .versio.yaml file.", fname, vers));
      return Ok(Some(ProjSummary::new_file(name, dir.to_slash_lossy(), "EDIT_ME", "pattern", "EDIT_ME", &["gem"])));
    }
  }

  Ok(None)
}

/// Names the projects found under the same name after their directory, as a config can't have a name twice.
fn name_uniquely(projs: &mut [ProjSummary]) {
  let mut counts: HashMap<String, usize> = HashMap::new();
  for proj in projs.iter() {
    *counts.entry(proj.name.clone()).or_default() += 1;
  }

  let mut taken = HashSet::new();
  for proj in projs.iter_mut() {
    let name = match proj.root() {
      Some(root) if counts[&proj.name] > 1 => format!("{}-{}", proj.name, root),
      _ => proj.name.clone()
    };
    proj.name = first_free(name, &mut taken);
  }
}

/// `base`, or `base_2`, `base_3`... the first one not `taken` yet, which it then takes.
fn first_free(base: String, taken: &mut HashSet<String>) -> String {
  let free = if taken.contains(&base) {
    (2 ..).map(|d| format!("{}_{}", base, d)).find(|v| !taken.contains(v)).unwrap()
  } else {
    base
  };
  taken.insert(free.clone());
  free
}

fn extract_name<F: FnOnce(String) -> Result<Mark>>(file: &Path, find: F) -> Result<String> {
  std::fs::read_to_string(file)
    .map_err(|e| e.into())
    .and_then(find)
    .context("no name found")
    .map(|mark| mark.value().to_string())
}

fn write_yaml(projs: &[ProjSummary]) -> Result<()> {
  let yaml = generate_yaml(projs);
  Ok(std::fs::write(CONFIG_FILENAME, yaml)?)
}

fn generate_yaml(projs: &[ProjSummary]) -> String {
  let mut yaml = String::new();
  yaml.push_str("options:\n");
  yaml.push_str("  prev_tag: \"versio-prev\"\n");
  yaml.push('\n');

  if !projs.is_empty() {
    yaml.push_str("projects:\n");
  }

  let mut prefixes = HashSet::new();
  for (id, proj) in projs.iter().enumerate() {
    writeln!(yaml, "  - name: {}", quoted(proj.name())).unwrap();
    if let Some(root) = proj.root() {
      writeln!(yaml, "    root: {}", quoted(root)).unwrap();
    }
    writeln!(yaml, "    id: {}", id + 1).unwrap();
    writeln!(yaml, "    tag_prefix: {}", quoted(&proj.tag_prefix(projs.len(), &mut prefixes))).unwrap();
    if proj.tag_prefix_separator() != "-" {
      writeln!(yaml, "    tag_prefix_separator: {}", quoted(proj.tag_prefix_separator())).unwrap();
    }
    if !proj.labels().is_empty() {
      if proj.labels().len() == 1 {
        writeln!(yaml, "    labels: {}", quoted(&proj.labels()[0])).unwrap();
      } else {
        yaml.push_str("    labels:\n");
        for l in proj.labels() {
          writeln!(yaml, "      - {}", quoted(l)).unwrap();
        }
      }
    }
    yaml.push_str("    version:\n");
    proj.append_version(&mut yaml);

    if !proj.hooks().is_empty() {
      let mut hooks: Vec<_> = proj.hooks().iter().collect();
      hooks.sort_by_key(|(k1, _)| *k1);
      yaml.push_str("    hooks:\n");
      for (k, v) in hooks {
        writeln!(yaml, "      {}: '{}'", k, yaml_escape_single(v)).unwrap();
      }
    }

    if proj.subs() {
      yaml.push_str("    subs: {}\n");
    }
    yaml.push('\n');
  }

  yaml.push_str("sizes:\n");
  yaml.push_str("  use_angular: true\n");
  yaml.push_str("  fail: [\"*\"]\n");

  yaml
}

const PAUSE_IGNORE: &str = "/.versio-paused";

fn append_ignore() -> Result<()> {
  let existing = match std::fs::read_to_string(".gitignore") {
    Ok(existing) => existing,
    Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
    Err(e) => return Err(e.into())
  };
  if existing.lines().any(|l| l.trim() == PAUSE_IGNORE) {
    return Ok(());
  }
  let mut file = OpenOptions::new().create(true).append(true).open(".gitignore")?;
  if !existing.is_empty() && !existing.ends_with('\n') {
    file.write_all(b"\n")?;
  }
  Ok(writeln!(file, "{}", PAUSE_IGNORE)?)
}

struct ProjSummary {
  name: String,
  labels: Vec<String>,
  tag_prefix_separator: String,
  root: String,
  subs: bool,
  version: VersionSummary,
  hooks: HashMap<String, String>
}

impl ProjSummary {
  pub fn new_file(
    name: impl ToString, root: impl ToString, file: impl ToString, file_type: impl ToString, parts: impl ToString,
    labels: &[impl ToString]
  ) -> ProjSummary {
    ProjSummary {
      name: name.to_string(),
      root: root.to_string(),
      subs: false,
      labels: labels.iter().map(|s| s.to_string()).collect(),
      tag_prefix_separator: "-".into(),
      version: VersionSummary::File(FileVersionSummary::new(
        file.to_string(),
        file_type.to_string(),
        parts.to_string()
      )),
      hooks: HashMap::new()
    }
  }

  pub fn hook(&mut self, key: &str, val: &str) -> &mut ProjSummary {
    self.hooks.insert(key.into(), val.into());
    self
  }

  pub fn new_tags(name: impl ToString, root: impl ToString, subs: bool, labels: &[impl ToString]) -> ProjSummary {
    ProjSummary {
      name: name.to_string(),
      root: root.to_string(),
      subs,
      labels: labels.iter().map(|s| s.to_string()).collect(),
      tag_prefix_separator: "-".into(),
      version: VersionSummary::Tag(TagVersionSummary::new()),
      hooks: HashMap::new()
    }
  }

  fn name(&self) -> &str { &self.name }
  fn labels(&self) -> &[String] { &self.labels }
  fn hooks(&self) -> &HashMap<String, String> { &self.hooks }
  fn subs(&self) -> bool { self.subs }
  fn tag_prefix_separator(&self) -> &str { &self.tag_prefix_separator }

  fn root(&self) -> Option<&str> {
    // The walk starts from `./`, which a directory found at the top is named after.
    let root = self.root.strip_prefix("./").unwrap_or(&self.root);
    if root.is_empty() || root == "." { None } else { Some(root) }
  }

  fn tag_prefix(&self, projs_len: usize, prefixes: &mut HashSet<String>) -> String {
    let prefix = if projs_len == 1 { "".into() } else { tag_sanitize(&self.name) };
    first_free(prefix, prefixes)
  }

  fn append_version(&self, yaml: &mut String) {
    match &self.version {
      VersionSummary::File(f) => f.append(yaml),
      VersionSummary::Tag(t) => t.append(yaml)
    }
  }
}

enum VersionSummary {
  File(FileVersionSummary),
  Tag(TagVersionSummary)
}

struct FileVersionSummary {
  file: String,
  file_type: String,
  parts: String
}

impl FileVersionSummary {
  pub fn new(file: String, file_type: String, parts: String) -> FileVersionSummary {
    FileVersionSummary { file, file_type, parts }
  }

  pub fn append(&self, yaml: &mut String) {
    writeln!(yaml, "      file: {}", quoted(&self.file)).unwrap();
    if self.file_type == "pattern" {
      writeln!(yaml, "      {}: '{}'", self.file_type, yaml_escape_single(&self.parts)).unwrap();
    } else {
      writeln!(yaml, "      {}: {}", self.file_type, quoted(&self.parts)).unwrap();
    }
  }
}

fn yaml_escape_single(val: &str) -> String { val.replace('\'', "''") }

/// A YAML double-quoted scalar: JSON strings are valid YAML, escapes included.
fn quoted(val: &str) -> String { serde_json::Value::from(val).to_string() }

struct TagVersionSummary {}

impl TagVersionSummary {
  pub fn new() -> TagVersionSummary { TagVersionSummary {} }

  pub fn append(&self, yaml: &mut String) {
    yaml.push_str("      tags:\n");
    yaml.push_str("        default: \"0.0.0\"\n");
  }
}

fn tag_sanitize(name: &str) -> String {
  // match the logic of `config::legal_tag`
  let mut prefix: String =
    name.chars().filter(|c| c.is_ascii() && (*c == '/' || *c == '_' || *c == '-' || c.is_alphanumeric())).collect();

  if prefix.is_empty() {
    return "_".into();
  }

  let char0 = prefix.chars().next().unwrap();
  if char0 != '_' && !char0.is_alphabetic() {
    prefix = format!("_{}", prefix);
  }

  prefix
}

//! The shell that runs the commands of a configuration: hooks, version getters and setters.

use std::process::Command;

/// Builds `bash -e -c <cmd> [args...]`, run in `root` when one is given.
///
/// In `args`, the first item becomes `$0` and the next ones `$1`, `$2`...: values passed this way are never
/// parsed by the shell.
pub fn bash(cmd: &str, root: Option<&str>, args: &[&str]) -> Command {
  let mut command = Command::new("bash");
  if let Some(root) = root {
    command.current_dir(root);
  }
  command.args(["-e", "-c", cmd]).args(args);
  command
}

#[cfg(test)]
mod test {
  use super::bash;
  use std::path::Path;

  #[test]
  fn bash_argv() {
    let command = bash("echo \"$1\"", Some("sub"), &["versio-set", "1.2.3"]);
    assert_eq!(command.get_program(), "bash");
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["-e", "-c", "echo \"$1\"", "versio-set", "1.2.3"]);
    assert_eq!(command.get_current_dir(), Some(Path::new("sub")));
  }

  #[test]
  fn bash_without_root() {
    let command = bash("true", None, &[]);
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["-e", "-c", "true"]);
    assert_eq!(command.get_current_dir(), None);
  }
}

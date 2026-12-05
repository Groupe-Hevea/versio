//! Versio is a version management utility.

#![forbid(unsafe_code)]

use tracing_subscriber::{EnvFilter, fmt, prelude::*};
use versio::errors::{ClosedOutput, Result};

#[tokio::main(flavor = "current_thread")]
async fn main() {
  if let Err(e) = run().await {
    use std::io::Write;
    // The reader of the output has what it wanted: nothing went wrong.
    if e.is::<ClosedOutput>() {
      std::process::exit(0);
    }
    let stderr = &mut std::io::stderr();

    writeln!(stderr, "Error: {:?}", e).expect("Error writing to stderr.");
    std::process::exit(1);
  }
}

async fn run() -> Result<()> {
  let format = fmt::format()
    .with_level(true)
    .with_target(false)
    .with_thread_ids(false)
    .with_thread_names(false)
    .with_source_location(false)
    .pretty()
    .with_source_location(false);

  // The logs go to the standard error: the standard output is the command's, which a machine may read.
  let layer = fmt::layer().event_format(format).with_writer(std::io::stderr);
  tracing_subscriber::registry().with(layer).with(EnvFilter::from_default_env()).init();

  versio::cli::run().await
}

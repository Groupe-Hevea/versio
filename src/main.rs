//! Versio is a version management utility.

#![forbid(unsafe_code)]

use tracing_subscriber::{EnvFilter, fmt, prelude::*};
use versio::errors::Result;

#[tokio::main(flavor = "current_thread")]
async fn main() {
  if let Err(e) = run().await {
    use std::io::Write;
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

  tracing_subscriber::registry().with(fmt::layer().event_format(format)).with(EnvFilter::from_default_env()).init();

  versio::cli::run().await
}

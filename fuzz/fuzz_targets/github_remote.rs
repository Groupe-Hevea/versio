#![no_main]

use libfuzzer_sys::fuzz_target;
use versio::fuzzing::github_remote;

// A remote URL: a GitHub one gives a non-empty owner and repository.
fuzz_target!(|input: &[u8]| {
  if let Some((owner, repo)) = github_remote(input) {
    for part in [&owner, &repo] {
      assert!(!part.is_empty() && !part.contains('/'), "{:?}/{:?}", owner, repo);
    }
  }
});

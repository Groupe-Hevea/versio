//! A fake GitHub GraphQL API: answers the commit history query from a local bare repository.

use super::Sandbox;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::Command;
use std::sync::{Arc, Mutex};

/// A pull request, as the API reports it for the commits it's associated with.
#[derive(Clone)]
pub struct Pr {
  pub number: u32,
  pub title: String,
  pub head_ref: String,
  pub base_oid: String,
  /// The commit the pull request ends at, which GitHub also keeps as `refs/pull/<number>/head`: none for a pull request
  /// whose head GitHub has lost track of, as if it reported no `headRefOid` and had no such ref.
  pub head_oid: Option<String>
}

/// How a pull request lands on main.
pub enum Landing<'a> {
  /// One squash commit with this message.
  Squash(&'a str),
  /// A merge commit, as GitHub's "Create a merge commit" makes it.
  MergeCommit
}

/// Pull request `number`: makes `commits` on a new `branch` from main, then lands it on main. Returns the commits that
/// the API associates with the pull request: those of the branch, and the one that landed it. The branch is not pushed.
pub fn pull_request(
  sb: &Sandbox, number: u32, title: &str, branch: &str, commits: &[(&str, &[(&str, &str)])], landing: Landing
) -> Vec<(String, Pr)> {
  let base = sb.git(&["rev-parse", "HEAD"]).trim().to_string();
  sb.git(&["checkout", "-q", "-b", branch]);
  for (message, files) in commits {
    sb.commit(message, files);
  }
  let head = sb.git(&["rev-parse", "HEAD"]).trim().to_string();
  let range = format!("main..{}", branch);
  let mut oids: Vec<String> = sb.git(&["rev-list", &range]).lines().map(String::from).collect();
  sb.git(&["checkout", "-q", "main"]);
  match landing {
    Landing::Squash(message) => {
      sb.git(&["merge", "-q", "--squash", branch]);
      sb.git(&["commit", "-q", "-m", message]);
    }
    Landing::MergeCommit => {
      let message = format!("Merge pull request #{} from acme/{}", number, branch);
      sb.git(&["merge", "-q", "--no-ff", "-m", &message, branch]);
    }
  }
  oids.push(sb.git(&["rev-parse", "HEAD"]).trim().to_string());
  let pr = Pr { number, title: title.into(), head_ref: branch.into(), base_oid: base, head_oid: Some(head) };
  oids.into_iter().map(|oid| (oid, pr.clone())).collect()
}

pub struct FakeApi {
  pub url: String,
  /// The `Authorization` header of each request, if it has one.
  pub tokens: Arc<Mutex<Vec<Option<String>>>>
}

impl FakeApi {
  /// Serves the remote of `sb` until the test process ends; `prs` maps a commit id to its associated pull request.
  /// The head of each pull request is pushed there as `refs/pull/<number>/head`, as GitHub keeps it.
  pub fn start(sb: &Sandbox, prs: HashMap<String, Pr>) -> FakeApi {
    let repo = sb.remote.clone().expect("no remote");
    for pr in prs.values() {
      if let Some(head) = &pr.head_oid {
        sb.git(&["push", "-q", "-f", "origin", &format!("{}:refs/pull/{}/head", head, pr.number)]);
      }
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/graphql", listener.local_addr().unwrap());
    let tokens = Arc::new(Mutex::new(Vec::new()));
    let seen = tokens.clone();
    std::thread::spawn(move || {
      for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        let (token, body) = read_request(&mut stream);
        seen.lock().unwrap().push(token);
        let response = answer(&repo, &prs, &body).to_string();
        let reply = format!(
          "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
          response.len(),
          response
        );
        stream.write_all(reply.as_bytes()).unwrap();
      }
    });
    FakeApi { url, tokens }
  }
}

/// The token and the body of a request.
fn read_request(stream: &mut std::net::TcpStream) -> (Option<String>, serde_json::Value) {
  let mut reader = BufReader::new(stream);
  let mut length = 0;
  let mut token = None;
  loop {
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let line = line.trim_end();
    if line.is_empty() {
      break;
    }
    match line.split_once(':') {
      Some((name, value)) if name.eq_ignore_ascii_case("content-length") => length = value.trim().parse().unwrap(),
      Some((name, value)) if name.eq_ignore_ascii_case("authorization") => token = Some(value.trim().to_string()),
      _ => {}
    }
  }
  let mut body = vec![0; length];
  reader.read_exact(&mut body).unwrap();
  (token, serde_json::from_slice(&body).unwrap())
}

/// Commits per page: small, so that versio has to follow several pages.
const PAGE: usize = 2;

/// The history from the requested commit, a page at a time; the cursor is the offset of the next page. Like GitHub, no
/// commit for one that the remote doesn't have.
fn answer(repo: &PathBuf, prs: &HashMap<String, Pr>, body: &serde_json::Value) -> serde_json::Value {
  let sha = body["variables"]["sha"].as_str().unwrap();
  let known = Command::new("git").current_dir(repo).args(["cat-file", "-e", &format!("{}^{{commit}}", sha)]).status();
  if !known.unwrap().success() {
    return serde_json::json!({"data": {"repository": {"commit": null}}});
  }
  let out = Command::new("git").current_dir(repo).args(["log", "--format=%H %P", sha]).output().unwrap();
  let after: usize = body["variables"]["after"].as_str().map_or(0, |c| c.parse().unwrap());
  let all: Vec<_> = String::from_utf8(out.stdout)
    .unwrap()
    .lines()
    .map(|line| {
      let mut ids = line.split(' ');
      let oid = ids.next().unwrap();
      let parents: Vec<_> = ids.map(|p| serde_json::json!({"node": {"oid": p}})).collect();
      let associated: Vec<_> = prs
        .get(oid)
        .map(|pr| {
          serde_json::json!({"node": {
            "number": pr.number, "title": pr.title, "state": "MERGED", "headRefName": pr.head_ref, "headRefOid": pr.head_oid,
            "baseRefOid": pr.base_oid
          }})
        })
        .into_iter()
        .collect();
      serde_json::json!({"oid": oid, "associatedPullRequests": {"edges": associated}, "parents": {"edges": parents}})
    })
    .collect();
  let next = after + PAGE;
  let nodes: Vec<_> = all.iter().skip(after).take(PAGE).collect();
  let has_next = next < all.len();
  serde_json::json!({"data": {"repository": {"commit": {"history": {
    "pageInfo": {"hasNextPage": has_next, "endCursor": has_next.then(|| next.to_string())},
    "nodes": nodes
  }}}}})
}

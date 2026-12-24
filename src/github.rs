//! Interactions with github API v4.

use crate::errors::Result;
use crate::git::{Auth, CommitInfoBuf, FromTagBuf, FullPr, GithubInfo, Repo, Span, pull_ref};
use octocrab::Octocrab;
use serde::Deserialize;
use std::collections::{HashMap, HashSet, VecDeque};
use tokio::task::JoinSet;
use tracing::warn;

/// The most GraphQL requests in flight at once. GitHub's secondary rate limits allow 2000 points a minute on the
/// GraphQL API, and a query like ours costs one: 6 requests in flight that take 200 ms each already make 1800 a minute.
const MAX_IN_FLIGHT: usize = 6;

/// Find all changes in a repo more cleverly than `git rev-parse begin..end` using the GitHub v4 GraphQL API.
///
/// This method groups the commits into pull requests (PRs), starting with "PR zero" (which is an artificial
/// group that contains all commits in the given range) and for each commit, ask the GitHub API for "associated
/// pull requests". For each such associated PR, it performs a rev-parse on the base/head of that PR to search
/// for more commits, and continues recursively. Each commit found may placed into more than one PR.
///
/// When a commit is found where it itself does not belong to one of its own associated PRs' "base..head"
/// rev-parse, we assume that this is the result of a "squash merge" from that PR (or some other type of PR
/// rebase). The squash commit is excluded from all PRs: instead the PR's own commits are examined normally. In
/// this way, the original type and size information from the PR is preserved.
#[allow(clippy::map_entry)]
pub async fn changes(auth: &Option<Auth>, repo: &Repo, baseref: FromTagBuf, headref: String) -> Result<Changes> {
  let mut all_commits = Commits::default();
  let mut all_prs = HashMap::new();

  let mut discover_order = 0;
  let mut queue = VecDeque::new();
  let pr_zero = FullPr::lookup(repo, baseref, headref.clone(), 0, "".into(), discover_order)?;
  discover_order += 1;
  let seed = pr_zero.span().ok_or_else(|| bad!("Unable to get oid for seed ref \"{}\".", headref))?;
  // GitHub only knows the commits that the remote has: those of a branch ahead of it are commits outside any pull
  // request, as at the remote level, and the history it reports starts from the remote's head.
  match repo.remote_head_behind() {
    Some(remote) => {
      let remote_spec = remote.to_string();
      let local_only = repo.commits_between(remote_spec.as_str().into(), seed.end(), false)?;
      let local_only: Vec<String> = local_only.map(|c| c.map(|c| c.id())).collect::<Result<_>>()?;
      // Unless all of them are local, as when the remote has nothing since the previous release.
      let local: HashSet<&str> = local_only.iter().map(String::as_str).collect();
      if pr_zero.commits().iter().any(|c| !local.contains(c.id())) {
        queue.push_back(seed.ending_at(remote));
      }
      all_commits.extend(local_only);
    }
    None => queue.push_back(seed)
  }
  all_prs.insert(pr_zero.number(), pr_zero);

  let github_info = match repo.github_info(auth) {
    Ok(github_info) => github_info,
    Err(e) => {
      warn!("Not using the GitHub API, commits are not grouped by pull request: {:#}", e);
      return Ok(Changes::new(all_prs, all_commits));
    }
  };
  let url = graphql_url(std::env::var("GITHUB_GRAPHQL_URL").ok().as_deref(), github_info.server())?;
  let octo = client(&github_info, &url)?;

  // A breadth-first search, one level at a time. The commits of a span only depend on the span, so a whole level is
  // fetched at once; the answers are then read in the order of the queue, and the spans they add wait for the next
  // level, exactly as if the spans were fetched one by one.
  while !queue.is_empty() {
    let level: Vec<Span> = queue.drain(..).collect();
    let answers = commits_of_level(&octo, &github_info, &url, &level).await;
    // The pull requests met for the first time are looked up below, each fetching its head: fetch them in one go.
    let new_heads = answers.iter().flat_map(|answer| answer.iter().flatten()).flat_map(ApiCommit::pr_heads);
    let new_heads: Vec<String> = new_heads.filter(|number| !all_prs.contains_key(number)).map(pull_ref).collect();
    repo.prefetch(new_heads.iter().map(String::as_str));
    for (span, answer) in level.iter().zip(answers) {
      let commit_list = answer?;
      let commit_list: Vec<_> = commit_list
        .into_iter()
        .filter_map(|commit| {
          if all_commits.seen.contains(commit.oid()) {
            return None;
          }

          let mut retain = true;
          let (oid, prs) = commit.extract();
          for pr in prs.merged_or_open() {
            let number = pr.number();
            if !all_prs.contains_key(&number) {
              let full_pr = match pr.lookup(repo, discover_order) {
                Ok(pr) => pr,
                Err(e) => return Some(Err(e))
              };
              discover_order += 1;
              if let Some(span) = full_pr.span() {
                queue.push_back(span);
              }
              all_prs.insert(number, full_pr);
            }
            let full_pr = all_prs.get_mut(&number).unwrap();

            if full_pr.best_guess() {
              full_pr.add_commit(CommitInfoBuf::guess(oid.clone()));
            } else if !full_pr.contains(&oid) {
              retain = false;
            }
          }

          if retain {
            Some(Ok(oid))
          } else {
            all_prs.get_mut(&span.number()).unwrap().add_exclude(&oid);
            None
          }
        })
        .collect::<Result<_>>()?;

      all_commits.extend(commit_list);
    }
  }

  Ok(Changes::new(all_prs, all_commits))
}

/// The commits found so far, in the order they were found.
#[derive(Default)]
struct Commits {
  seen: HashSet<String>,
  ordered: Vec<String>
}

impl Commits {
  fn extend(&mut self, oids: Vec<String>) {
    for oid in oids {
      if self.seen.insert(oid.clone()) {
        self.ordered.push(oid);
      }
    }
  }
}

/// The commits of each span of `level`, in its order, with at most `MAX_IN_FLIGHT` spans fetched at once.
async fn commits_of_level(
  octo: &Octocrab, github_info: &GithubInfo, url: &reqwest::Url, level: &[Span]
) -> Vec<Result<Vec<ApiCommit>>> {
  let mut answers: Vec<Option<Result<Vec<ApiCommit>>>> = level.iter().map(|_| None).collect();
  let mut spans = level.iter().cloned().enumerate();
  let mut in_flight = JoinSet::new();
  loop {
    while in_flight.len() < MAX_IN_FLIGHT
      && let Some((index, span)) = spans.next()
    {
      let (octo, github_info, url) = (octo.clone(), github_info.clone(), url.to_string());
      in_flight.spawn(async move { (index, commits_from_v4_api(&octo, &github_info, &url, &span).await) });
    }
    let Some(joined) = in_flight.join_next().await else { break };
    let (index, answer) = joined.unwrap_or_else(|e| std::panic::resume_unwind(e.into_panic()));
    answers[index] = Some(answer);
  }
  answers.into_iter().map(|answer| answer.expect("every span was fetched")).collect()
}

/// The client of the API at `url`: it only sends the token to the host of its base address.
fn client(github_info: &GithubInfo, url: &reqwest::Url) -> Result<Octocrab> {
  let octo = Octocrab::builder().base_uri(url.origin().ascii_serialization())?;
  let octo = match github_info.token() {
    Some(token) => octo.personal_token(token.clone()),
    None => octo
  };
  Ok(octo.build()?)
}

/// The GraphQL endpoint: `var` (`GITHUB_GRAPHQL_URL`) when set, as GitHub Actions does (also for GitHub Enterprise
/// Server), or else the one of the GitHub at `server`. The token goes with each request: over https only, or to this
/// machine.
fn graphql_url(var: Option<&str>, server: &str) -> Result<reqwest::Url> {
  let default = match server {
    "https://github.com" => "https://api.github.com/graphql".to_string(),
    server => format!("{}/api/graphql", server)
  };
  let var = var.filter(|var| !var.is_empty()).unwrap_or(&default);
  let url = reqwest::Url::parse(var).map_err(|e| bad!("The GitHub API {:?} isn't a URL: {}", var, e))?;
  let host = url.host_str().unwrap_or_default();
  let ip = host.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>();
  let loopback = host == "localhost" || ip.is_ok_and(|ip| ip.is_loopback());
  match url.scheme() {
    "https" => Ok(url),
    "http" if loopback => Ok(url),
    _ => bail!("The GitHub API at {} would get the token in clear: use https.", var)
  }
}

const HISTORY_QUERY: &str = r#"query associatedPRs($since:GitTimestamp!, $sha:String!, $repo:String!, $owner:String!, $after:String){
  repository(name:$repo, owner:$owner){
    commit:object(expression: $sha){
      ... on Commit {
        history(first:100, since:$since, after:$after) {
          pageInfo {
            hasNextPage
            endCursor
          }
          nodes { ...commitResult }
        }
      }
    }
  }
}

fragment commitResult on Commit {
    oid
    associatedPullRequests(first:10) {
      edges {
        node {
          number
          title
          state
          headRefName
          headRefOid
          baseRefOid
        }
      }
    }
    parents(first:10) {
      edges {
        node {
          oid
        }
      }
    }
}"#;

/// All commits of `span` with their pull requests, following the history pages.
async fn commits_from_v4_api(
  octo: &Octocrab, github_info: &GithubInfo, url: &str, span: &Span
) -> Result<Vec<ApiCommit>> {
  let mut nodes = Vec::new();
  let mut after: Option<String> = None;
  loop {
    let variables = serde_json::json!({
      "sha": span.end().to_string(),
      "since": span.since().to_string(),
      "owner": github_info.owner_name(),
      "repo": github_info.repo_name(),
      "after": after
    });
    let full_query = serde_json::json!({"query": HISTORY_QUERY, "variables": variables});
    let response: ChangesResponse = octo.post(url, Some(&full_query)).await?;
    let history = response.into_history()?;
    nodes.extend(history.nodes);
    match history.page_info {
      PageInfo { has_next_page: true, end_cursor: Some(cursor) } => after = Some(cursor),
      _ => break
    }
  }

  // Remove anything reachable by span.begin(), keeping the order of the history.
  let by_oid: HashMap<&str, &ApiCommit> = nodes.iter().map(|c| (c.oid(), c)).collect();
  let mut removed = HashSet::new();
  let mut remqueue: VecDeque<String> = span.begin().map(|begin| begin.to_string()).into_iter().collect();
  while let Some(rem) = remqueue.pop_front() {
    if let Some(commit) = by_oid.get(rem.as_str())
      && removed.insert(rem.clone())
    {
      remqueue.extend(commit.parents.edges.iter().map(|edge| edge.node.oid.clone()));
    }
  }

  Ok(nodes.into_iter().filter(|c| !removed.contains(c.oid())).collect())
}

/// The commits since the previous release, and their groups by pull request: both in the order they were found.
pub struct Changes {
  commits: Vec<String>,
  groups: Vec<FullPr>
}

impl Changes {
  fn new(groups: HashMap<u32, FullPr>, commits: Commits) -> Changes {
    let mut groups: Vec<FullPr> = groups.into_values().collect();
    groups.sort_by_key(FullPr::discovery_order);
    Changes { commits: commits.ordered, groups }
  }

  pub fn commits(&self) -> &[String] { &self.commits }
  pub fn groups(&self) -> &[FullPr] { &self.groups }
  pub fn into_groups(self) -> Vec<FullPr> { self.groups }
}

/// A GraphQL response: `data` can be partial or missing when there are `errors`.
#[derive(Deserialize)]
struct ChangesResponse {
  data: Option<Data>,
  #[serde(default)]
  errors: Vec<GraphqlError>
}

impl ChangesResponse {
  fn into_history(self) -> Result<History> {
    if !self.errors.is_empty() {
      let messages: Vec<_> = self.errors.into_iter().map(|e| e.message).collect();
      bail!("GitHub API error: {}", messages.join("; "));
    }
    self
      .data
      .and_then(|d| d.repository)
      .and_then(|r| r.commit)
      .map(|c| c.history)
      .ok_or_else(|| bad!("GitHub API returned no commit history."))
  }
}

#[derive(Deserialize)]
struct GraphqlError {
  message: String
}

#[derive(Deserialize)]
struct Data {
  repository: Option<RawRepository>
}

#[derive(Deserialize)]
struct RawRepository {
  commit: Option<TopCommit>
}

#[derive(Deserialize)]
struct TopCommit {
  history: History
}

#[derive(Deserialize)]
struct History {
  #[serde(rename = "pageInfo")]
  page_info: PageInfo,
  nodes: Vec<ApiCommit>
}

#[derive(Deserialize)]
struct PageInfo {
  #[serde(rename = "hasNextPage")]
  has_next_page: bool,
  #[serde(rename = "endCursor")]
  end_cursor: Option<String>
}

#[derive(Deserialize)]
struct ApiCommit {
  oid: String,
  #[serde(rename = "associatedPullRequests")]
  associated_pull_requests: PrList,
  parents: ParentList
}

impl ApiCommit {
  fn extract(self) -> (String, PrList) { (self.oid, self.associated_pull_requests) }
  fn oid(&self) -> &str { &self.oid }

  /// The numbers of the merged and open PRs of the commit.
  fn pr_heads(&self) -> impl Iterator<Item = u32> {
    let prs = self.associated_pull_requests.edges.iter().map(|e| &e.node);
    prs.filter(|n| n.is_merged_or_open()).map(|n| n.number)
  }
}

#[derive(Deserialize)]
struct ParentList {
  edges: Vec<ParentEdge>
}

#[derive(Deserialize)]
struct ParentEdge {
  node: ParentNode
}

#[derive(Deserialize)]
struct ParentNode {
  oid: String
}

#[derive(Deserialize)]
struct PrList {
  edges: Vec<PrEdge>
}

impl PrList {
  /// The merged and the open PRs: only the closed ones are left out.
  fn merged_or_open(self) -> impl Iterator<Item = PrEdgeNode> {
    self.edges.into_iter().map(|e| e.node).filter(PrEdgeNode::is_merged_or_open)
  }
}

#[derive(Deserialize)]
struct PrEdge {
  node: PrEdgeNode
}

#[derive(Deserialize)]
struct PrEdgeNode {
  number: u32,
  state: String,
  title: String,
  #[serde(rename = "headRefName")]
  head_ref_name: String,
  /// The commit the pull request ends at: missing from the answers of older GitHub Enterprise Servers.
  #[serde(rename = "headRefOid", default)]
  head_ref_oid: Option<String>,
  #[serde(rename = "baseRefOid")]
  base_ref_oid: String
}

impl PrEdgeNode {
  pub fn number(&self) -> u32 { self.number }
  fn is_merged_or_open(&self) -> bool { self.state == "MERGED" || self.state == "OPEN" }

  /// The pull request, from its base to its head (see `Repo::pull_head`): not the branch of its name on the remote,
  /// which may be gone, or another one, as for a pull request from a fork.
  pub fn lookup(self, repo: &Repo, discover_order: usize) -> Result<FullPr> {
    let head = repo.pull_head(self.number, self.head_ref_oid.as_deref());
    let base = FromTagBuf::new(self.base_ref_oid, false);
    FullPr::spanning(repo, base, self.head_ref_name, head, self.number, self.title, discover_order)
  }
}

#[cfg(test)]
mod test {
  use super::{ChangesResponse, graphql_url};

  /// The token goes to the GraphQL endpoint over https, or to this machine, as the tests do.
  #[test]
  fn graphql_url_needs_https_but_on_loopback() {
    const GITHUB: &str = "https://github.com";
    for unset in [None, Some("")] {
      assert_eq!(graphql_url(unset, GITHUB).unwrap().as_str(), "https://api.github.com/graphql");
      let enterprise = graphql_url(unset, "https://ghe.example.com:8443").unwrap();
      assert_eq!(enterprise.as_str(), "https://ghe.example.com:8443/api/graphql");
    }
    assert!(graphql_url(None, "http://ghe.example.com").is_err());
    for url in [
      "https://api.github.com/graphql",
      "https://ghe.example.com/api/graphql",
      "http://127.0.0.1:8080/graphql",
      "http://localhost/graphql",
      "http://[::1]:8080/graphql"
    ] {
      assert_eq!(graphql_url(Some(url), GITHUB).unwrap().as_str(), url);
    }
    for url in ["http://api.github.com/graphql", "http://10.0.0.1/graphql", "ftp://127.0.0.1/graphql", "api"] {
      assert!(graphql_url(Some(url), GITHUB).is_err(), "{}", url);
    }
  }

  fn parse(json: &str) -> ChangesResponse { serde_json::from_str(json).unwrap() }

  #[test]
  fn history_page() {
    let history = parse(
      r#"{"data":{"repository":{"commit":{"history":{
        "pageInfo":{"hasNextPage":true,"endCursor":"abc"},
        "nodes":[{"oid":"1234","associatedPullRequests":{"edges":[{"node":{"number":7,"title":"t","state":"MERGED",
          "headRefName":"feat","baseRefOid":"5678"}}]},
          "parents":{"edges":[{"node":{"oid":"5678"}}]}}]}}}}}"#
    )
    .into_history()
    .unwrap();
    assert!(history.page_info.has_next_page);
    assert_eq!(history.page_info.end_cursor.as_deref(), Some("abc"));
    assert_eq!(history.nodes.len(), 1);
  }

  #[test]
  fn errors_are_reported() {
    let err = parse(r#"{"data":null,"errors":[{"message":"Bad credentials"}]}"#).into_history().err().unwrap();
    assert!(err.to_string().contains("Bad credentials"), "{}", err);
  }

  #[test]
  fn missing_commit_is_an_error() {
    assert!(parse(r#"{"data":{"repository":{"commit":null}}}"#).into_history().is_err());
  }
}

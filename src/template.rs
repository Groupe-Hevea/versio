//! Reading and rendering the changelog templates.

use crate::errors::Result;
use crate::plan::model::{Changelog, ChangelogEntry};
use crate::snapshot::ProjLine;
use liquid::ParserBuilder;
use path_slash::PathBufExt;
use std::path::{Path, PathBuf};

/// The changelog `tmpl` renders for the version of `proj`, after `old_content`.
pub fn construct_changelog_html(cl: &Changelog, proj: ProjLine, old_content: String, tmpl: String) -> Result<String> {
  let tmpl = ParserBuilder::with_stdlib().build()?.parse(&tmpl)?;
  let nowymd = jiff::Timestamp::now().strftime("%Y-%m-%d").to_string();

  let pr_count = cl
    .entries()
    .iter()
    .filter(|entry| match entry {
      ChangelogEntry::Pr(pr, _) => pr.commits().iter().any(|c| c.included()),
      _ => false
    })
    .count();

  let mut prs = Vec::new();
  let mut dps = Vec::new();

  for entry in cl.entries() {
    match entry {
      ChangelogEntry::Pr(pr, size) => {
        if !pr.commits().iter().any(|c| c.included()) {
          continue;
        }

        let mut commits = Vec::new();
        for c in pr.commits().iter().filter(|c| c.included()) {
          commits.push(liquid::object!({
            "href": c.url().as_deref().unwrap_or(""),
            "link": c.url().is_some(),
            "shorthash": c.oid()[.. 7].to_string(),
            "size": c.size().to_string(),
            "summary": c.summary(),
            "message": c.message().trim()
          }));
        }

        let pr_name = if pr.number() == 0 {
          if pr_count == 1 { "Commits".to_string() } else { "Other commits".to_string() }
        } else {
          format!("PR {}", pr.number())
        };

        prs.push(liquid::object!({
          "title": pr.title(),
          "name": pr_name,
          "size": size.to_string(),
          "href": pr.url().as_deref().unwrap_or(""),
          "link": pr.number() > 0 && pr.url().is_some(),
          "commits": commits
        }));
      }
      ChangelogEntry::Dep(proj_id, name) => {
        dps.push(liquid::object!({
          "id": proj_id.to_string(),
          "name": name
        }));
      }
    }
  }

  let globals = liquid::object!({
    "project": {
      "id": proj.id.to_string(),
      "name": proj.name,
      "tag_prefix": proj.tag_prefix.unwrap_or_default(),
      "tag_prefix_separator": proj.tag_prefix_separator,
      "version": proj.version.clone(),
      "full_version": proj.full_version.unwrap_or_default(),
      "root": proj.root.unwrap_or_default(),
    },
    "release": {
      "date": nowymd,
      "prs": prs,
      "deps": dps,
      "version": proj.version
    },
    "old_content": old_content,
    "content_marker": format!("CONTENT {}", nowymd)
  });

  Ok(tmpl.render(&globals)?)
}

pub async fn read_template(tmpl_url: &str, base_path: Option<&Path>, forward_slash: bool) -> Result<String> {
  let Some((protocol, rest)) = tmpl_url.split_once(':') else {
    bail!("Template URL has no protocol: {}", tmpl_url);
  };
  match protocol {
    "builtin" => match rest {
      "html" => Ok(include_str!("tmpl/changelog.liquid").to_string()),
      "json" => Ok(include_str!("tmpl/json.liquid").to_string()),
      _ => bail!("Unknown builtin template: {}", rest)
    },
    "file" => {
      let path = if forward_slash { PathBuf::from_slash(rest) } else { PathBuf::from(rest) };
      match base_path {
        Some(base_path) => Ok(std::fs::read_to_string(base_path.join(path))?),
        None => Ok(std::fs::read_to_string(path)?)
      }
    }
    // Over plain http, the template could be altered on the way, and it writes files that get committed.
    "http" => bail!("Template {} is fetched over plain http: use https.", tmpl_url),
    "https" => {
      // Redirects to plain http are refused too.
      let client = reqwest::Client::builder().https_only(true).build()?;
      let resp = client.get(tmpl_url).send().await?;
      if !resp.status().is_success() {
        bail!("Unsuccessful request to {}: {}", tmpl_url, resp.status().as_u16());
      }
      Ok(resp.text().await?)
    }
    _ => bail!("Unrecognized template protocol: {}", protocol)
  }
}

#[cfg(test)]
mod test {
  use super::read_template;

  /// A template fetched over plain http could be altered on the way: it is refused before any request.
  #[tokio::test(flavor = "current_thread")]
  async fn plain_http_templates_are_refused() {
    let err = read_template("http://127.0.0.1:9/changelog.liquid", None, true).await.unwrap_err();
    assert!(err.to_string().contains("use https"), "{err}");
  }
}

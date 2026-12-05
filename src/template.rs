//! Reading and rendering the changelog templates.

use crate::errors::Result;
use crate::plan::model::{Changelog, ChangelogEntry};
use crate::snapshot::ProjLine;
use liquid::ParserBuilder;
use liquid_core::{Display_filter, Filter, FilterReflection, ParseFilter, Runtime, Value, ValueView};
use path_slash::PathBufExt;
use std::path::{Path, PathBuf};

/// The changelog `tmpl` renders for the version of `proj`, after `old_content`. Besides the standard filters, a
/// template has `json`, which writes a text as a JSON string.
pub fn construct_changelog_html(cl: &Changelog, proj: ProjLine, old_content: String, tmpl: String) -> Result<String> {
  let tmpl = ParserBuilder::with_stdlib().filter(Json).build()?.parse(&tmpl)?;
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

/// The `json` filter: its input as a JSON string, between quotes and escaped.
#[derive(Clone, ParseFilter, FilterReflection)]
#[filter(name = "json", description = "Writes the input as a JSON string.", parsed(JsonFilter))]
struct Json;

#[derive(Debug, Default, Display_filter)]
#[name = "json"]
struct JsonFilter;

impl Filter for JsonFilter {
  fn evaluate(&self, input: &dyn ValueView, _runtime: &dyn Runtime) -> liquid_core::Result<Value> {
    let text = input.to_kstr();
    let json = serde_json::to_string(text.as_str()).map_err(|e| liquid_core::Error::with_msg(e.to_string()))?;
    Ok(Value::scalar(json))
  }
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
  use super::{construct_changelog_html, read_template};
  use crate::config::ProjectId;
  use crate::plan::model::{Changelog, CommitMeta};
  use crate::snapshot::ProjLine;
  use crate::version::Size;

  /// Texts that JSON and HTML must escape: quotes, a backslash, a newline, a tab, markup.
  const TRICKY: &str = "a \"quoted\" \\ back\nslash\t<b>&amp;</b>";

  /// Two pull requests and two dependencies, with tricky texts everywhere.
  fn tricky_changelog() -> Changelog {
    let commit = |n: u32| {
      let oid = format!("{:040}", n);
      let url = Some(format!("https://example.com/c/{}?a=1&b=\"2\"", n));
      (CommitMeta::new(oid, format!("fix: {} {}", n, TRICKY), format!("fix: {}\n\n{}\n", n, TRICKY), url), Size::Patch)
    };
    let url = |n: u32| Some(format!("https://example.com/pr/{}", n));
    let mut changelog = Changelog::of_pr(7, format!("PR {}", TRICKY), url(7), vec![commit(1), commit(2)]).with_pr(
      8,
      TRICKY.to_string(),
      url(8),
      vec![commit(3)]
    );
    changelog.add_dep(ProjectId::from_id(2), TRICKY);
    changelog.add_dep(ProjectId::from_id(3), "plain");
    changelog
  }

  fn render(template: &str) -> String {
    let proj = ProjLine {
      id: ProjectId::from_id(1),
      name: TRICKY.into(),
      tag_prefix: Some("project".into()),
      tag_prefix_separator: "-".into(),
      version: "1.2.3".into(),
      full_version: Some("project-v1.2.3".into()),
      root: None
    };
    construct_changelog_html(&tricky_changelog(), proj, "<p>old</p>".into(), template.to_string()).unwrap()
  }

  /// Every text that comes from the commits, the pull requests or the projects is escaped; the old content, which the
  /// template wrote itself, is not.
  #[test]
  fn builtin_html_escapes_the_texts() {
    let out = render(include_str!("tmpl/changelog.liquid"));
    assert!(!out.contains("<b>"), "{}", out);
    assert!(out.contains("PR a &quot;quoted&quot; \\ back"), "{}", out);
    assert!(out.contains("&lt;b&gt;&amp;amp;&lt;/b&gt;"), "{}", out);
    assert!(out.contains("href=\"https://example.com/c/1?a=1&amp;b=&quot;2&quot;\""), "{}", out);
    assert!(out.contains("<p>old</p>"), "{}", out);
  }

  #[test]
  fn builtin_json_is_json() {
    let out = render(include_str!("tmpl/json.liquid"));
    let json: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{}:\n{}", e, out));
    let release = &json["release"];
    assert_eq!(release["deps"][0]["name"], TRICKY);
    assert_eq!(release["deps"][1]["name"], "plain");
    assert_eq!(release["prs"][0]["title"], format!("PR {}", TRICKY));
    assert_eq!(release["prs"][1]["title"], TRICKY);
    let commit = &release["prs"][0]["commits"][1];
    assert_eq!(commit["summary"], format!("fix: 2 {}", TRICKY));
    assert_eq!(commit["message"], format!("fix: 2\n\n{}", TRICKY));
    assert_eq!(commit["href"], "https://example.com/c/2?a=1&b=\"2\"");
    assert_eq!(commit["link"], true);
  }

  /// A template fetched over plain http could be altered on the way: it is refused before any request.
  #[tokio::test(flavor = "current_thread")]
  async fn plain_http_templates_are_refused() {
    let err = read_template("http://127.0.0.1:9/changelog.liquid", None, true).await.unwrap_err();
    assert!(err.to_string().contains("use https"), "{err}");
  }
}

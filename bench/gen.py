#!/usr/bin/env python3
"""Synthetic monorepo generator for the versio benchmarks (see docs/performance.md).

Writes a git fast-import stream (deterministic: fixed seed and dates) and imports it into a new repository.

Usage: gen.py DIR --projects P --commits C --files F --tags T [--prs N --pr-commits K]

Layout:
  .versio.yaml, changelog.liquid, README.md, docs/*
  p/gXX/pNNNN/{Version.toml, src/fK.txt}  (every 4th project is tag-based: no Version.toml)
History:
  root commit -> H historical commits (T lightweight tags on them) -> versio-prev (annotated, versions json)
  -> C commits (conventional messages, F files each)
  Smart mode (--prs N): after versio-prev, N pull requests of K commits each, on branches pr/N, squash-merged
  on main (one commit per PR); writes DIR/prs.json (oid -> PR) for the fake GitHub API.
"""
import argparse, json, os, random, subprocess, sys

ap = argparse.ArgumentParser()
ap.add_argument("dir")
ap.add_argument("--projects", type=int, default=20)
ap.add_argument("--commits", type=int, default=1000)
ap.add_argument("--files", type=int, default=3)
ap.add_argument("--tags", type=int, default=200)
ap.add_argument("--prs", type=int, default=0)
ap.add_argument("--pr-commits", type=int, default=3)
ap.add_argument("--seed", type=int, default=42)
a = ap.parse_args()

rnd = random.Random(a.seed)
P, C, F, T = a.projects, a.commits, a.files, a.tags
POOL = max(4, F)                      # files per project
BASE_TIME = 1_700_000_000
GROUP = 50

def root(i): return "p/g%02d/p%04d" % (i // GROUP, i)
def name(i): return "p%04d" % i
def tag_based(i): return i % 4 == 3

CHANGELOG = """## {{ project.name }}
<!-- ### VERSIO BEGIN CONTENT ### -->
### {{ release.version }}
{% for pr in release.prs -%}
{% for commit in pr.commits -%}
- {{ commit.size }}: {{ commit.summary }}
{% endfor -%}
{% endfor -%}
{% for dep in release.deps -%}
- dep {{ dep.name }}
{% endfor -%}
{{ old_content }}
<!-- ### VERSIO END CONTENT ### -->
"""

def config():
    out = ['options:\n  prev_tag: "versio-prev"\n\nprojects:\n']
    for i in range(P):
        out.append('  - name: "%s"\n    id: %d\n    root: "%s"\n    tag_prefix: "%s"\n' % (name(i), i + 1, root(i), name(i)))
        out.append('    excludes: ["CHANGELOG.md"]\n')
        deps = []
        if i % 5 == 0 and i > 0: deps.append(i)          # depends on the previous project (id i)
        if i % 10 == 3 and i > 3: deps.append(1)          # depends on the hub, project 0 (id 1)
        if deps:
            out.append("    depends:\n" + "".join('      %d:\n        size: "match"\n' % d for d in deps))
        if tag_based(i):
            out.append('    version:\n      tags:\n        default: "0.0.0"\n')
        else:
            out.append('    version:\n      file: "Version.toml"\n      toml: "package.version"\n')
            out.append('    changelog:\n      file: "CHANGELOG.md"\n      template: "file:../../../changelog.liquid"\n')
    out.append("""
sizes:
  use_angular: true
  major: [breaking, incompatible]
  minor: [feature, enhancement]
  patch: [build, fix]
  none: ["*"]
  fail: ["-"]

commit:
  message: "chore(versio): generate release"
""")
    return "".join(out)

os.makedirs(a.dir, exist_ok=True)
subprocess.run(["git", "init", "-q", "-b", "main", a.dir], check=True)
for k, v in [("user.name", "Stress"), ("user.email", "stress@example.com"), ("gc.auto", "0")]:
    subprocess.run(["git", "-C", a.dir, "config", k, v], check=True)
fi = subprocess.Popen(["git", "-C", a.dir, "fast-import", "--quiet", "--done"], stdin=subprocess.PIPE)
out = fi.stdin

mark = 0
clock = BASE_TIME
def data(b):
    if isinstance(b, str): b = b.encode()
    out.write(b"data %d\n" % len(b)); out.write(b); out.write(b"\n")

def commit(msg, changes, ref="refs/heads/main", parent=None, merge=None):
    """changes: list of (path, content or None for delete). Returns the mark."""
    global mark, clock
    mark += 1; clock += 60
    out.write(b"commit %s\nmark :%d\n" % (ref.encode(), mark))
    out.write(b"author Dev <dev@example.com> %d +0000\ncommitter Dev <dev@example.com> %d +0000\n" % (clock, clock))
    data(msg)
    if parent: out.write(b"from :%d\n" % parent)
    if merge: out.write(b"merge :%d\n" % merge)
    for path, content in changes:
        if content is None: out.write(b"D %s\n" % path.encode())
        else:
            out.write(b"M 100644 inline %s\n" % path.encode()); data(content)
    return mark

def light_tag(tag, m): out.write(b"reset refs/tags/%s\nfrom :%d\n\n" % (tag.encode(), m))

# --- root commit
version = {i: "0.0.0" for i in range(P)}
files = [(".versio.yaml", config()), ("changelog.liquid", CHANGELOG), ("README.md", "stress repo\n")]
files += [("docs/d%d.md" % k, "doc %d\n" % k) for k in range(10)]
for i in range(P):
    if not tag_based(i): files.append((root(i) + "/Version.toml", '[package]\nversion = "0.0.0"\n'))
    files += [(root(i) + "/src/f%d.txt" % k, "init\n") for k in range(POOL)]
last = commit("chore: initial import", files)

# --- historical commits and tags (before versio-prev)
H = max(1, min(T, 2000))
hist = []
for h in range(H):
    i = h % P
    last = commit("chore: history %d" % h, [(root(i) + "/src/f0.txt", "hist %d\n" % h)], parent=last)
    hist.append(last)
for t in range(T):
    i = t % P
    v = "0.%d.0" % (t // P + 1)
    version[i] = v
    light_tag("%s-v%s" % (name(i), v), hist[t * H // T])

# Version.toml of file-based projects = the last version
vt = [(root(i) + "/Version.toml", '[package]\nversion = "%s"\n' % version[i]) for i in range(P) if not tag_based(i)]
last = commit("chore(versio): previous release", vt, parent=last)
prev = last
annotation = json.dumps({"versions": {str(i + 1): version[i] for i in range(P)}})
out.write(b"tag versio-prev\nfrom :%d\ntagger Versio <noreply@versio.invalid> %d +0000\n" % (prev, clock))
data(annotation)

# --- conventional commits since versio-prev
KINDS = [("feat", 30), ("fix", 35), ("chore", 18), ("docs", 5), ("refactor", 5), ("feat!", 4), ("footer", 3)]
TOT = sum(w for _, w in KINDS)
def message(c):
    r = rnd.randrange(TOT)
    for k, w_ in KINDS:
        if r < w_: break
        r -= w_
    scope = "(s%d)" % rnd.randrange(20) if rnd.random() < 0.5 else ""
    if k == "footer": return "feat%s: change %d\n\nBody of change %d.\n\nBREAKING CHANGE: api %d\n" % (scope, c, c, c)
    if k == "feat!": return "feat%s!: change %d\n" % (scope, c)
    return "%s%s: change %d\n\nSome body text for change %d.\n" % (k, scope, c, c)

def touched(c, n):
    r = rnd.random()
    if r < 0.85:                                  # one project
        i = rnd.randrange(P); off = rnd.randrange(POOL)
        return [(root(i) + "/src/f%d.txt" % ((off + k) % POOL), "c%d k%d\n" % (c, k)) for k in range(n)]
    if r < 0.95:                                  # several projects
        res = []
        for k in range(n):
            i = rnd.randrange(P)
            res.append((root(i) + "/src/f%d.txt" % rnd.randrange(POOL), "c%d k%d\n" % (c, k)))
        return list(dict(res).items())
    return [("docs/d%d.md" % (k % 10), "c%d k%d\n" % (c, k)) for k in range(min(n, 10))]

prs = {}
if a.prs == 0:
    for c in range(C):
        last = commit(message(c), touched(c, F), parent=last)
else:
    # Smart mode: N pull requests of K commits on branches pr/N, each squash-merged on main as one commit.
    for n in range(1, a.prs + 1):
        base = last
        head = base
        ids = []
        union = {}
        for k in range(a.pr_commits):
            ch = touched(n * 1000 + k, F)
            head = commit(message(n * 1000 + k), ch, ref="refs/heads/pr/%d" % n, parent=head)
            union.update(dict(ch))
            ids.append(head)
        last = commit("fix: pull request %d (#%d)\n" % (n, n), list(union.items()), parent=base)
        ids.append(last)
        prs[n] = (base, ids)

out.write(b"done\n")
out.close()
if fi.wait() != 0: sys.exit("fast-import failed")

if prs:
    # Resolve marks to oids through the branch tips and their first-parent chains.
    def revlist(ref):
        return subprocess.run(["git", "-C", a.dir, "rev-list", "--first-parent", "--reverse", ref],
                              check=True, capture_output=True, text=True).stdout.split()
    main = revlist("main")                      # root, history, prev, squashes...
    squashes = main[-a.prs:]
    base_of = {}
    table = {}
    for n in range(1, a.prs + 1):
        branch = revlist("pr/%d" % n)[-a.pr_commits:]
        base_oid = main[-a.prs - 1] if n == 1 else squashes[n - 2]
        pr = {"number": n, "title": "Pull request %d" % n, "headRefName": "pr/%d" % n, "headRefOid": branch[-1],
              "baseRefOid": base_oid}
        for oid in branch + [squashes[n - 1]]:
            table[oid] = pr
    with open(os.path.join(a.dir, ".git", "prs.json"), "w") as f:
        json.dump(table, f)

subprocess.run(["git", "-C", a.dir, "pack-refs", "--all"], check=True)
subprocess.run(["git", "-C", a.dir, "checkout", "-q", "-f", "main"], check=True)

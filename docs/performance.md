# Performance

How long versio takes, and how much memory it uses, as a monorepo grows: in
projects, in commits since the previous release, in files per commit, in
tags, and in pull requests at the smart level. This page says how to measure
it, records the numbers before and after the work that made versio scale, and
says what to do for a large repository in CI.

## Measuring

The `bench/` directory generates synthetic monorepos and times versio on
them. It needs `python3` and `git`.

```
$ task bench:stress P=1000 C=50000 F=10 T=20000
$ task bench:smart N=1000 K=3 LATENCY_MS=200
```

`task bench:stress` builds versio in release mode, then runs
`bench/stress.sh P C F T`. `bench/gen.py` generates (deterministically,
through `git fast-import`) a repository of P projects under `p/gNN/pNNNN/`
(one in four versioned by its tags, the others by a `Version.toml`, with
changelogs and a few dependencies), T lightweight tags on its history, the
`versio-prev` tag, then C conventional commits of F files each: most change
one project, some several, some none. `P`, `C`, `F` and `T` default to 20,
1000, 3 and 200. The script times `show`, `plan`, `release --dry-run` and
`release` (on a copy) at the local level.

`task bench:smart` runs `bench/smart.sh N K`: N pull requests of K commits
each, squash-merged since the previous release, a bare remote reached through
a fake ssh, and a fake GitHub GraphQL API (`bench/fake_github.py`) that
answers from that remote, adding `LATENCY_MS` to each answer. It times
`plan` and `release --dry-run` at the smart level, and counts the API
requests.

Each run adds a line per command to `target/bench/results.tsv` (or
`smart.tsv`): wall time, peak RSS, exit status, and an md5 of what the
command printed, or for a release, of the refs and the tree it left (the
commit and tag dates are fixed, and signing is off). Generated repositories
stay in `target/bench/repos/` and are reused. To compare two builds, run
the scripts directly with `VERSIO=path/to/versio` and `OUT=dir`: the same md5
means the same output.

## Before and after

Measured on 16 cores and 39 GB (WSL2), one run per point; runs vary by about
±20 %. "Before" is the build before this work, "after" the build after it;
every output that both builds produced has the same md5. Time in seconds /
peak RSS in MB.

| point | P | C | F | T | | show | plan | release --dry-run | release |
|---|---|---|---|---|---|---|---|---|---|
| base | 20 | 1k | 3 | 200 | before | 0.03 / 15 | 0.17 / 16 | 0.16 / 17 | 0.24 / 18 |
| | | | | | after | 0.01 / 16 | 0.03 / 19 | 0.04 / 19 | 0.06 / 20 |
| C=50k | 20 | 50k | 3 | 200 | before | 1.29 / 56 | 9.13 / 111 | 9.00 / 110 | 10.33 / 111 |
| | | | | | after | 0.28 / 73 | 0.92 / 205 | 1.01 / 205 | 1.07 / 205 |
| C=200k | 20 | 200k | 3 | 200 | before | 4.51 / 183 | 30.85 / 400 | | 33.57 / 397 |
| | | | | | after | 1.16 / 250 | 3.89 / 546 | | 4.37 / 546 |
| C=500k | 20 | 500k | 3 | 200 | before | 12.23 / 505 | 81.24 / 980 | | |
| | | | | | after | 8.37 / 584 | 17.96 / 1196 | | 20.65 / 1199 |
| P=3000 | 3000 | 1k | 3 | 200 | before | 0.19 / 27 | 1.81 / 82 | 2.23 / 82 | 16.45 / 83 |
| | | | | | after | 0.17 / 27 | 0.31 / 46 | 0.34 / 45 | 0.84 / 46 |
| P=10000 | 10000 | 1k | 3 | 200 | before | 0.79 / 50 | 9.97 / 232 | 10.70 / 233 | fails after 302 s (1) |
| | | | | | after | 0.48 / 52 | 0.98 / 106 | 1.02 / 106 | 2.45 / 108 |
| big company | 1000 | 50k | 10 | 20k | before | 2.39 / 102 | 60.93 / 1040 | 63.30 / 1043 | 87.71 / 1039 |
| | | | | | after | 0.43 / 117 | 2.01 / 277 | 2.26 / 276 | 2.70 / 276 |
| huge | 3000 | 200k | 10 | 50k | before | 25.12 / 352 | > 600 (2) | > 600 (2) | |
| | | | | | after | 1.90 / 416 | 12.36 / 837 | 15.26 / 838 | 15.09 / 837 |
| huge, C=500k | 3000 | 500k | 10 | 50k | after | 8.92 / 931 | 37.62 / 1904 | | 43.98 / 1887 |

(1) The annotation of `versio-prev` went to `git tag` as one argument,
longer than Linux allows (E2BIG): fixed, it now goes through stdin.
(2) Stopped after 600 s, at 6 GB and growing.

At the smart level (20 projects, pull requests of 3 commits), the time is that
of the API: versio makes N + 1 + N/100 requests, 6 at a time, as before.

| pull requests | latency per request | before | after |
|---|---|---|---|
| 1000 | 0 | 1.01 / 25 | 0.67 / 36 |
| 5000 | 0 | 4.86 / 60 | 3.51 / 111 |
| 100 | 200 ms | 3.91 / 16 | 3.87 / 18 |
| 1000 | 200 ms | 36.53 / 25 | 36.20 / 35 |

### Step by step

Each change is its own commit, measured on its own build (plan of C=50k,
release of P=3000, show of the huge point; time in seconds):

| change | C=50k plan | P=3000 release | huge show |
|---|---|---|---|
| before | 9.13 | 16.45 | 25.12 |
| a changed file is only matched against the projects whose includes may cover it; projects indexed by id | | 3.00 | |
| a commit is only logged in the changelogs of the projects it changes | | 2.80 | |
| one walk of the history and one diff per commit, shared by the plan and the last commits | 7.11 | 2.51 | |
| a 64 MiB object cache | 5.15 | 2.45 | |
| the config of a commit is only read when the commit changes it | 3.65 | 2.34 | |
| the tags of the projects written by one `git update-ref --stdin` | | 1.08 | 16.98 |
| a tag pattern only matched against the tags that start like it | | | 13.74 |
| the tags indexed by commit when looking for the latest one | | | 1.54 |
| the commits of a long walk diffed on up to 8 threads | 0.93 | 0.86 | |

The second change is mostly about memory: the plan of the big company point
went from 1 GB to 0.24 GB (the plan kept every commit for every project).
Diffing on several threads takes 30 to 130 MB more; with the object cache,
small repositories use a few MB more than before.

### Where it breaks now

- **Commits since the previous release**: with 20 projects and 3 files per
  commit, `plan` passes 10 s at about 350k commits, and would pass 60 s at
  about a million (extrapolated: it grows a bit faster than linearly). With
  3000 projects and 10 files per commit, it passes 10 s at about 170k commits,
  and 60 s at about 700k. `show` passes 10 s at about 550k commits: it walks
  them all to find the latest tags (see the commit-graph below). Memory is
  about 2.4 KB per commit (4 KB with 10 files per commit).
- **Projects**: 10000 projects release in 2.5 s. Beyond about 10000 projects
  (in this layout), `.versio.yaml` has more than 250000 YAML nodes, and its
  parser refuses it ("budget breached"): that limit comes before any time limit.
- **Pull requests at the smart level**: bound by the latency of the API, at 6
  requests in flight; at 200 ms a request, a release passes 60 s at about 1700
  pull requests.
- Files per commit and tags grow linearly and stay cheap.

## Large repositories in CI

versio needs the history since the previous release: check out with
`fetch-depth: 0`. On a long history, a commit-graph makes walking it much
cheaper: versio (through gitoxide) uses it when it is there. Write it after the
checkout:

```yaml
- uses: actions/checkout@v7
  with:
    fetch-depth: 0
- run: git commit-graph write --reachable
```

On 200k commits, writing it takes 1.1 s, and `show` then takes 0.27 s instead
of 1.16 s (on 50k commits, 0.07 s instead of 0.28 s). The plan, which diffs
each commit, gains less. Locally, `git config fetch.writeCommitGraph true`
keeps it up to date.

## Choices

- versio keeps the objects it reads in a 64 MiB cache, unless the git
  configuration sets `gitoxide.objects.cacheLimit`.
- The commits of a walk of at least 512 commits are diffed on up to 8 threads,
  with at least 256 commits each; the results are kept by commit and read in
  the order of the walk, so the plan is the same as diffing them one by one.
- At the smart level, versio keeps 6 GraphQL requests in flight. GitHub's
  secondary rate limits allow 2000 points a minute on the GraphQL API, and a
  history query costs at least one: at 200 ms a request, 6 in flight already
  make about 1800 a minute.
- When no project has a tag between the previous release and HEAD (the usual
  case), `show` still walks those commits to find out: telling it without the
  walk means walking the history before the previous release instead, which
  is usually longer. The walk costs about 5 µs a commit once the tags are
  indexed by commit, and much less with a commit-graph; the plan and the
  release reuse it rather than walking again.

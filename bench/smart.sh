#!/usr/bin/env bash
# Usage: bench/smart.sh N K
#   Generates a repository of N pull requests of K commits each, squash-merged since the previous release, with a
#   bare remote reached over a fake ssh and a fake GitHub GraphQL API (fake_github.py), then times versio at the
#   smart level: wall time, peak RSS, the API requests it made and an md5 of what it printed.
# Environment:
#   VERSIO      the binary to time (target/release/versio)
#   LATENCY_MS  added by the fake API to each answer, to model GitHub (0)
#   OUT         where the sandbox, logs and smart.tsv go (target/bench)
#   TIMEOUT     seconds before a command is stopped (600)
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
VERSIO=$(realpath "${VERSIO:-$HERE/../target/release/versio}")
OUT=$(mkdir -p "${OUT:-$HERE/../target/bench}" && cd "${OUT:-$HERE/../target/bench}" && pwd)
N=$1 K=$2
LAT=${LATENCY_MS:-0}
TIMEOUT=${TIMEOUT:-600}
NAME="smart_n${N}_k${K}_lat${LAT}"
SB="$OUT/repos/$NAME"
LOGS="$OUT/logs/$NAME"
TSV="$OUT/smart.tsv"
mkdir -p "$LOGS"
[ -f "$TSV" ] || printf 'point\tcmd\twall_s\tmaxrss_mb\texit\trequests\tmd5\tversio\n' > "$TSV"

rm -rf "$SB" && mkdir -p "$SB/home/bin" "$SB/home/github/acme"
WORK="$SB/work"
python3 "$HERE/gen.py" "$WORK" --projects 20 --commits 0 --files 3 --tags 200 --prs "$N" --pr-commits "$K" \
  > "$LOGS/gen.log" 2>&1 || { echo "generation failed: $LOGS/gen.log"; exit 1; }

# The remote holds the pull request branches, and their heads as GitHub keeps them (refs/pull/N/head); it is reached
# over a fake ssh, as in tests/common/mod.rs.
git clone -q --bare "$WORK" "$SB/home/github/acme/ci.git"
git -C "$WORK" push -q "$SB/home/github/acme/ci.git" 'refs/heads/pr/*:refs/pull/*/head'
cat > "$SB/home/bin/ssh" <<EOF
#!/bin/sh
cd "$SB/home/github" || exit 1
while [ \$# -gt 0 ]; do
  case "\$1" in
    -o | -p | -i | -l) shift 2 ;;
    -*) shift ;;
    *) break ;;
  esac
done
shift
exec sh -c "\$*"
EOF
chmod +x "$SB/home/bin/ssh"
export HOME="$SB/home" GIT_CONFIG_NOSYSTEM=1 PATH="$SB/home/bin:$PATH"
git -C "$WORK" for-each-ref --format='delete %(refname)' refs/heads/pr | git -C "$WORK" update-ref --stdin
git -C "$WORK" remote add origin git@github.com:acme/ci.git
git -C "$WORK" fetch -q origin main
git -C "$WORK" branch -q -u origin/main main

LATENCY_MS=$LAT python3 "$HERE/fake_github.py" "$SB/home/github/acme/ci.git" "$WORK/.git/prs.json" "$SB/port" &
SRV=$!
trap 'kill $SRV 2>/dev/null' EXIT
for _ in $(seq 100); do [ -s "$SB/port" ] && break; sleep 0.1; done
API="http://127.0.0.1:$(cat "$SB/port")"
export GITHUB_GRAPHQL_URL="$API/graphql" GITHUB_TOKEN=fake

requests() { python3 -c 'import json, sys, urllib.request; print(json.load(urllib.request.urlopen(sys.argv[1]))["requests"])' "$API/stats"; }
run() { # label args...
  local label=$1 before w r x
  shift
  before=$(requests)
  (cd "$WORK" && /usr/bin/time -f '%e %M %x' -o "$LOGS/$label.time" timeout -k 5 "$TIMEOUT" "$VERSIO" "$@" \
    > "$LOGS/$label.out" 2> "$LOGS/$label.err")
  read -r w r x < <(tail -n 1 "$LOGS/$label.time")
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$NAME" "$label" "$w" "$((r / 1024))" "$x" "$(($(requests) - before))" \
    "$(md5sum < "$LOGS/$label.out" | cut -c1-12)" "$VERSIO" >> "$TSV"
  echo "$NAME $label: ${w}s $((r / 1024))MB exit=$x"
}
run plan -l smart plan
run dryrun -l smart release --dry-run
rm -rf "$SB"

#!/usr/bin/env bash
# Usage: bench/stress.sh P C F T
#   Generates a monorepo of P projects, C commits of F files each since the previous release and T tags (gen.py),
#   then times versio on it: wall time, peak RSS and an md5 of what each command printed (or, for a release, of the
#   refs and the tree it left), so that two builds can be compared for speed and for identical results.
# Environment:
#   VERSIO   the binary to time (target/release/versio)
#   CMDS     the commands to time, among check show plan dryrun release (show plan dryrun release)
#   OUT      where the repositories, logs and results.tsv go (target/bench); a generated repository is reused
#   TIMEOUT  seconds before a command is stopped (600)
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
VERSIO=$(realpath "${VERSIO:-$HERE/../target/release/versio}")
OUT=$(mkdir -p "${OUT:-$HERE/../target/bench}" && cd "${OUT:-$HERE/../target/bench}" && pwd)
P=$1 C=$2 F=$3 T=$4
NAME="p${P}_c${C}_f${F}_t${T}"
CMDS=${CMDS:-show plan dryrun release}
TIMEOUT=${TIMEOUT:-600}
REPO="$OUT/repos/$NAME"
LOGS="$OUT/logs/$NAME"
TSV="$OUT/results.tsv"
mkdir -p "$LOGS"
[ -f "$TSV" ] || printf 'point\tcmd\twall_s\tmaxrss_mb\texit\tmd5\tversio\n' > "$TSV"

if [ ! -d "$REPO" ]; then
  python3 "$HERE/gen.py" "$REPO.tmp" --projects "$P" --commits "$C" --files "$F" --tags "$T" > "$LOGS/gen.log" 2>&1 \
    || { echo "generation failed: $LOGS/gen.log"; exit 1; }
  mv "$REPO.tmp" "$REPO"
fi
git -C "$REPO" rev-list --count HEAD > /dev/null # warm the page cache

# Fixed dates and no signing, whatever the user's config: the commit and the tags of a release are then the same from
# one run to the next.
export GIT_AUTHOR_DATE='2025-01-01T00:00:00Z' GIT_COMMITTER_DATE='2025-01-01T00:00:00Z'
export GIT_CONFIG_COUNT=2 GIT_CONFIG_KEY_0=commit.gpgsign GIT_CONFIG_VALUE_0=false GIT_CONFIG_KEY_1=tag.gpgsign \
  GIT_CONFIG_VALUE_1=false

run() { # label dir args...
  local label=$1 dir=$2 w r x sum
  shift 2
  (cd "$dir" && /usr/bin/time -f '%e %M %x' -o "$LOGS/$label.time" timeout -k 5 "$TIMEOUT" "$VERSIO" "$@" \
    > "$LOGS/$label.out" 2> "$LOGS/$label.err")
  read -r w r x < <(tail -n 1 "$LOGS/$label.time")
  if [ "$label" = release ]; then
    sum=$( (git -C "$dir" rev-parse 'HEAD^{tree}'; git -C "$dir" for-each-ref) | md5sum | cut -c1-12)
  else
    sum=$(md5sum < "$LOGS/$label.out" | cut -c1-12)
  fi
  printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$NAME" "$label" "$w" "$((r / 1024))" "$x" "$sum" "$VERSIO" >> "$TSV"
  echo "$NAME $label: ${w}s $((r / 1024))MB exit=$x md5=$sum"
}

for cmd in $CMDS; do
  case $cmd in
    check | show | plan) run "$cmd" "$REPO" -l local "$cmd" ;;
    dryrun) run dryrun "$REPO" -l local release --dry-run ;;
    release)
      rm -rf "$REPO.release" && cp -a "$REPO" "$REPO.release"
      run release "$REPO.release" -l local release
      rm -rf "$REPO.release"
      ;;
    *) echo "unknown command $cmd" && exit 1 ;;
  esac
done

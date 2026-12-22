#!/bin/bash
set -u
ulimit -c 0
here=$(cd "$(dirname "$0")" && pwd)
out=${PAIR_OUT:-}
tag=${1:-}; rounds=${2:-}; exes=${3:-}; gets=${4:-}; cells=${5:-}
[ -n "$out" ] && [ -n "$tag" ] && [ -n "$rounds" ] && [ -n "$exes" ] && [ -n "$gets" ] && [ -n "$cells" ] || { echo "usage: PAIR_OUT=<directory> series.sh TAG ROUNDS \"EXE ...\" GETS CELL,CELL,..."; exit 2; }
[ -x "$out/bin/chase" ] || exit 3
cpu=${CPU:-8}
extra=(${EXTRA:-})
mkdir -p "$out/runs"
p=1
while [ "$p" -le "$rounds" ]; do
  a=$(taskset -c "$cpu" "$out/bin/chase" 4 0.4 1)
  printf '%s %s r%s.start %s\n' "$(date -u +%H:%M:%S)" "$tag" "$p" "$a" >> "$out/runs/$tag.probe"
  for cell in $(echo "$cells" | tr ',' ' '); do
    [ -n "$cell" ] || continue
    mapfile -t rows < <(bash "$here/cell.sh" "$cell")
    for exe in $exes; do
      [ -n "$exe" ] || continue
      bash "$here/one.sh" "$exe" "$gets" "$cpu" "$tag.$exe.$cell.$p" "${rows[@]}" "${extra[@]}"
      rm -f "$out/runs/$tag.$exe.$cell.$p.full"
    done
  done
  b=$(taskset -c "$cpu" "$out/bin/chase" 4 0.4 1)
  printf '%s %s r%s.end %s\n' "$(date -u +%H:%M:%S)" "$tag" "$p" "$b" >> "$out/runs/$tag.probe"
  printf '%s\n%s\n' "$a" "$b" | awk '{ for (j = 1; j <= NF; j++) if ($j ~ /^loads=/) { split($j, kv, "="); if (n == 0 || kv[2] + 0 < low) low = kv[2] + 0; n++ } } END { print (n < 2 || low < 15000000) ? "busy" : "quiet", low }' > "$out/runs/$tag.r$p.state"
  p=$((p + 1))
done
date -u +%H:%M:%S > "$out/runs/$tag.end"

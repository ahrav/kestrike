#!/bin/bash
set -u
out=${PAIR_OUT:-}
tag=${1:-}
[ -n "$out" ] && [ -n "$tag" ] || { echo "usage: PAIR_OUT=<directory> loss.sh TAG [all]"; exit 2; }
which=${2:-quiet}
for log in "$out/runs/$tag".*.log; do
  [ -f "$log" ] || continue
  key=$(basename "$log" .log); key=${key#"$tag".}; round=${key##*.}; cell=${key%.*}
  state=none
  [ -f "$out/runs/$tag.r$round.state" ] && state=$(cut -d' ' -f1 "$out/runs/$tag.r$round.state")
  [ "$which" = all ] || [ "$state" = quiet ] || continue
  awk -v cell="$cell" '
    /^PAIRPROF70 arm=/ { for (i = 1; i <= NF; i++) { n = split($i, kv, "="); v[kv[1]] = kv[2] }
      printf "%s row %s %s %s %s %s %s\n", cell, v["owner0_ns_per_get"], v["owner1_ns_per_get"], v["client0_ns_per_get"], v["client1_ns_per_get"], v["owner0_polls"], v["gets1"] }
    /^PAIRPROF13 arm=/ { for (i = 1; i <= NF; i++) { n = split($i, kv, "="); u[kv[1]] = kv[2] }
      if (u["requests"] != u["hits"]) printf "%s status short\n", cell }
    /^status / { if ($2 != 0) printf "%s status %s\n", cell, $2 }' "$log"
done | awk '
  function med(a, n,    i, j, t) { for (i = 1; i <= n; i++) for (j = i + 1; j <= n; j++) if (a[j] < a[i]) { t = a[i]; a[i] = a[j]; a[j] = t } return (n % 2) ? a[(n + 1) / 2] : (a[n / 2] + a[n / 2 + 1]) / 2 }
  $2 == "row" { k = $1; if (!(k in n)) order[++m] = k; n[k]++; o0[k, n[k]] = $3; o1[k, n[k]] = $4; c0[k, n[k]] = $5; c1[k, n[k]] = $6 }
  $2 == "status" { bad[$1]++ }
  END {
    printf "%-40s %2s | %-20s | %-20s | %-18s | %s\n", "executable.cell", "n", "owner first l/m/h", "owner second l/m/h", "first-second l/m/h", "client first, second"
    for (x = 1; x <= m; x++) {
      k = order[x]
      for (i = 1; i <= n[k]; i++) { a[i] = o0[k, i]; b[i] = o1[k, i]; d[i] = o0[k, i] - o1[k, i]; e[i] = c0[k, i]; f[i] = c1[k, i] }
      ma = med(a, n[k]); la = a[1]; ha = a[n[k]]
      mb = med(b, n[k]); lb = b[1]; hb = b[n[k]]
      md = med(d, n[k]); ld = d[1]; hd = d[n[k]]
      me = med(e, n[k]); mf = med(f, n[k])
      printf "%-40s %2d | %6.0f %6.0f %6.0f | %6.0f %6.0f %6.0f | %5.0f %5.0f %5.0f  | %6.0f %6.0f%s\n", k, n[k], la, ma, ha, lb, mb, hb, ld, md, hd, me, mf, (k in bad) ? " BADSTATUS" : ""
    }
  }'

# Commit rounds of the takeovers both builds commit, matched by scenario, root, shard, predecessor, successor and
# attempt, for the keys that have one commit round in each build.
# Input: [base lines, unit 2 lines], each slurped.
def takes(lines):
  (reduce (lines[] | select(.k == "start")) as $s ({}; .[$s.fleet] = $s)) as $f
  | [lines[] | select(.k == "take") | {key: "\($f[.fleet].scenario)/\($f[.fleet].root)/\(.shard)/\(.pred)/\(.succ)/\(.att)", round, double, pred_up}]
  | group_by(.key)
  | map({key: .[0].key, rounds: (map(.round) | unique), double: .[0].double, pred_up: .[0].pred_up})
  | map(select((.rounds | length) == 1))
  | map({key, value: {round: .rounds[0], double, pred_up}})
  | from_entries;
takes(.[0]) as $base | takes(.[1]) as $u2
| [$u2 | to_entries[] | select($base[.key] != null) | {key, double: .value.double, pred_up: .value.pred_up, base: $base[.key].round, u2: .value.round, delta: (.value.round - $base[.key].round)}]

# The witness flow of one shard and the health readings of every host in one history, between two rounds.
# Input: the recorder's lines, slurped. Arguments: --arg scenario, --argjson root, --argjson shard,
# --argjson from, --argjson to. The history is the first fleet of the lines with that scenario and root.
. as $all
| ([$all[] | select(.k == "start" and .scenario == $scenario and .root == $root) | .fleet] | .[0]) as $fleet
| $all[]
| select(.fleet == $fleet and .k != "start" and .k != "end" and .round >= $from and .round <= $to)
| if .k == "wit" and .shard == $shard then ["wit", .round, .att, .standby, .flowing, .last]
  elif .k == "health" then ["health", .round, .host, .healthy]
  elif .k == "st" and .shard == $shard then ["st", .round, .att, .owner, .standby, .entry.kind, .entry.mark, .state, .auth, .up, .sup]
  elif .k == "take" and .shard == $shard then ["take", .round, .pred, .succ, .att, .ending[0:30]]
  elif .k == "intent" and .shard == $shard then ["intent", .round, .succ]
  else empty end

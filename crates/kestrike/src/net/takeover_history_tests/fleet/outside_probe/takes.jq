# One row for each committed takeover, with the predecessor's attach entry at the commit and behind it.
# Input: the recorder's lines, slurped.
. as $all
| (reduce ($all[] | select(.k == "start")) as $s ({}; .[$s.fleet] = {scenario: $s.scenario, root: $s.root, identity: $s.identity})) as $fleets
| (reduce ($all[] | select(.k == "end")) as $e ({}; .[$e.fleet] = $e.round)) as $ends
| ([$all[] | select(.k == "pred")] | group_by([.fleet, .n]) | map({key: "\(.[0].fleet)/\(.[0].n)", value: .}) | from_entries) as $preds
| [$all[] | select(.k == "take")
   | . as $t
   | ($preds["\($t.fleet)/\($t.n)"] // []) as $later
   | ([$later[] | select((.now.entry | type) == "object" and .now.entry.kind == "Ended")] | .[0]) as $ended
   | ([$later[] | select((.now.entry | type) == "object" and .now.entry.mark == true)] | .[0]) as $mark
   | ([$later[] | select((.now.entry | type) == "object" and .now.entry.kind == "Gone")] | .[0]) as $gone
   | ([$later[] | select((.now.entry | type) == "object" and (.now.entry.kind == "Detach" or .now.entry.kind == "Force"))] | .[0]) as $detach
   | {
       identity: $fleets[$t.fleet].identity, scenario: $fleets[$t.fleet].scenario, root: $fleets[$t.fleet].root,
       shard: $t.shard, round: $t.round, pred: $t.pred, succ: $t.succ, att: $t.att, pred_up: $t.pred_up,
       same_volume: $t.same_volume,
       at_commit: (if ($t.entry | type) == "object" then $t.entry.kind else $t.entry end),
       mark_at_commit: (if ($t.entry | type) == "object" then $t.entry.mark else null end),
       pair_at_commit: (if ($t.entry | type) == "object" then $t.entry.pair else null end),
       ended_behind: ($ended.behind // null), mark_behind: ($mark.behind // null),
       gone_behind: ($gone.behind // null), detach_behind: ($detach.behind // null),
       to_end: (if $ends[$t.fleet] then $ends[$t.fleet] - $t.round else null end),
       ending: $t.ending
     }]
| unique_by([.identity, .shard, .round, .pred, .succ, .att])

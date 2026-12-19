# One row for each run of takeover periods of one standby on one shard that wrote nothing and that no commit of
# that standby on that shard follows: the takeovers the guard held to the run's end.
# Input: the recorder's lines of the unit 2 run, slurped.
. as $all
| (reduce ($all[] | select(.k == "start")) as $s ({}; .[$s.fleet] = {scenario: $s.scenario, root: $s.root, identity: $s.identity})) as $fleets
| (reduce ($all[] | select(.k == "end")) as $e ({}; .[$e.fleet] = $e.round)) as $ends
| ([$all[] | select(.k == "take")] | group_by([.fleet, .cell]) | map({key: "\(.[0].fleet)/\(.[0].cell)", value: .}) | from_entries) as $takes
| ([$all[] | select(.k == "st")] | group_by([.fleet, .cell]) | map({key: "\(.[0].fleet)/\(.[0].cell)", value: .}) | from_entries) as $states
| ([$all[] | select(.k == "fstep")] | group_by(.fleet) | map({key: .[0].fleet, value: .}) | from_entries) as $steps
| [$all[] | select(.k == "period" and .wrote == false)]
| group_by([.fleet, .cell, .succ, .owner, .att])
| map(. as $rows
    | $rows[0] as $first | $rows[-1] as $last
    | "\($first.fleet)/\($first.cell)" as $key
    | ([($takes[$key] // [])[] | select(.round >= $first.round)] | .[0]) as $commit
    | select($commit == null)
    | (($states[$key] // []) | .[-1]) as $final
    | ([($steps[$first.fleet] // [])[] | select(.round >= $first.round) | .steps[] | select(.[1] == $first.shard) | .[0]]) as $planned
    | {
        identity: $fleets[$first.fleet].identity, scenario: $fleets[$first.fleet].scenario, root: $fleets[$first.fleet].root,
        shard: $first.shard, owner: $first.owner, att: $first.att, succ: $first.succ,
        first: $first.round, last: $last.round, periods: ($rows | length),
        double: $first.double, loops_first: $first.loops, loops_last: $last.loops,
        to_end: (if $ends[$first.fleet] then $ends[$first.fleet] - $first.round else null end),
        final_owner: $final.owner, final_att: $final.att,
        final_entry: (if ($final.entry | type) == "object" then "\($final.entry.kind)\(if $final.entry.mark then "+mark" else "" end)" else $final.entry end),
        final_state: "\($final.state)/\($final.auth)", final_up: $final.up, final_sup: $final.sup,
        ends_planned: ([$planned[] | select(. == "End")] | length),
        detaches_planned: ([$planned[] | select(. == "Detach")] | length),
        releases_planned: ([$planned[] | select(. == "ReleaseAttach")] | length)
      })
| unique_by([.identity, .shard, .owner, .att, .succ, .first])

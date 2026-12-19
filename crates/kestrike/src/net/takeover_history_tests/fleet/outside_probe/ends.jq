# One row for each end of an owner's attach entry that lands while the shard record still names that owner.
# Input: the recorder's lines, slurped.
. as $all
| (reduce ($all[] | select(.k == "start")) as $s ({}; .[$s.fleet] = {scenario: $s.scenario, root: $s.root, identity: $s.identity})) as $fleets
| (reduce ($all[] | select(.k == "end")) as $e ({}; .[$e.fleet] = $e.round)) as $ends
| ([$all[] | select(.k == "period")] | group_by([.fleet, .cell]) | map({key: "\(.[0].fleet)/\(.[0].cell)", value: .}) | from_entries) as $periods
| [$all[] | select(.k == "st")]
| group_by([.fleet, .cell])
| map(. as $rows
    | [range(1; $rows | length) as $i
       | $rows[$i] as $c | $rows[$i - 1] as $p
       | select(($c.entry | type) == "object" and ($p.entry | type) == "object")
       | select($c.entry.kind == "Ended" and $p.entry.kind == "Attach")
       | select($c.owner == $p.owner and $c.att == $p.att and $c.g == $p.g)
       | ($rows[$i + 1:]) as $rest
       | ($rows[:$i]) as $past
       | def same: (.owner == $c.owner and .att == $c.att and .g == $c.g);
         ([$rest[] | select(same | not)] | .[0]) as $next
       | ([$rest[] | select(.state == "live" and .auth == "Serving" and (same | not))] | .[0]) as $serving
       | ([$rest[] | select(same and (.state != "live" or .auth != "Serving"))] | .[0]) as $out
       | ([$past[] | select(same)] | .[0]) as $began
       | ([$past[] | select(.owner == $c.owner and .g == $c.g and .att < $c.att)] | .[-1]) as $prior
       | ([($periods["\($c.fleet)/\($c.cell)"] // [])[] | select(.round <= $c.round)]) as $tries
       | {
           identity: $fleets[$c.fleet].identity, scenario: $fleets[$c.fleet].scenario, root: $fleets[$c.fleet].root,
           shard: $c.shard, round: $c.round, owner: $c.owner, att: $c.att, g: $c.g, standby: $c.standby,
           before: "\($p.state)/\($p.auth)", at: "\($c.state)/\($c.auth)", up: $c.up, sup: $c.sup,
           bumped_ahead: (if $began and $prior then $c.round - $began.round else null end),
           prior_att: ($prior.att // null),
           periods_at_prior_att: ([$tries[] | select($prior != null and .att == $prior.att)] | length),
           periods_at_this_att: ([$tries[] | select(.att == $c.att)] | length),
           out_behind: (if $out then $out.round - $c.round else null end),
           out: (if $out then "\($out.state)/\($out.auth)" else null end),
           next: (if $next == null then "none" elif $next.owner != $c.owner then "takeover" elif $next.g != $c.g then "flip" else "rerun" end),
           next_behind: (if $next then $next.round - $c.round else null end),
           serving_behind: (if $serving then $serving.round - $c.round else null end),
           to_end: (if $ends[$c.fleet] then $ends[$c.fleet] - $c.round else null end)
         }
      ])
| flatten
| unique_by([.identity, .shard, .round, .owner, .att])

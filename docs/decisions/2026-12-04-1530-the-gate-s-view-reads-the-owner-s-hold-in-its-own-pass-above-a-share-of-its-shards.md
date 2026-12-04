The gate's view names the owner's hold in one of two ways (PASS-SHARE in
`zone_loop::deploy`). While the gate holds at most a sixty-fourth of the
view's shards in rows, rounded up, the pass of `ZoneLoop::gate_view` reads no
owner's hold and `name_owner_holds` finds each shard of `Gate::watchable` by
two searches behind it, as the entry in
`docs/decisions/2026-12-04-0920-the-deploy-phase-names-the-owner-s-hold-on-watchable-shards.md`
states. Above that share the pass itself reads the owner's hold of every
shard, with the lines the view held before that entry, and no step follows
it, so the tick makes one pass of the view. The view takes the most shards
the set can hold from the iterator's upper size bound, which for
`Gate::watchable` is the gate's row count, and counts no shard. Reason:
`Gate::watchable` grows through a wave, the search for one shard costs what
the pass's reads of 35 to 50 shards' holds cost, and a fix may make no tick
slower than `main`. One deploy phase over a view of 4096 shards on an
m8g.4xlarge reads 390 microseconds on `main` and 376 here with 64 rows in the
gate, where its view reads 181 on `main` and 177 here; from 65 rows on the
view reads what `main`'s reads, 181, and the phase reads under `main`'s at
every count measured up to 4096 rows. Two earlier forms of this change are
withdrawn. With the searches kept up to an eighth of the view, and the pass
as it stands now, the phase read 444 microseconds at 512 rows against 423 on
`main`. With the hold named above the share in a second pass behind the
view's own, the tick held two passes where `main`'s holds one; that form was
not measured as a phase. Both ways give
the gate the same answers (WATCHED-SHARDS), which the zone-loop tests' tick
helpers hold on every tick, so the share moves cost alone: it is one
mechanism at two costs, with no second backend and no switch a caller sets.
A count of the watchable shards was set aside: it walks the gate's rows once
more, where the upper bound costs nothing and errs toward the pass.

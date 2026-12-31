# 2026-12-31. A hosted start refuses too many fetch boxes at configuration load

A hosted start refuses clients whose `fetch.boxes` together stand above
the receive pool's count less `dataplane.reserve` at configuration load,
ahead of its reservation, as `ConfigError::Boxes`, naming
`clients.fetch.boxes`. Before, no check of the load read that bound:
such a value would have ended at the start's driver stage where the
start reached it, refused by the request driver's build behind every
native stage and with the process's one start spent.

The load asks the request driver's own predicate, `boxes_fit` of
`crates/kestrike/src/net/driver/config.rs`, with the validated arena's
`PacketReceive` count less the reserve, and writes no comparison of its
own. The check stands behind each client's own checks and ahead of the
check of the `ReadResponse` pool. It takes one place in the order of the
load's checks and moves no check that stood. The refusal is no client's
own and stands under no client's index. The load reads the reserve from
the validated endpoint shape, `ValidEndpointConfig::receive_reserve` of
`crates/kestrike/src/net/memory.rs`, whose validator held it below the
receive pool's count.

The load judges the nominal figure, the pool's count less the reserve.
The driver's build judges the live view: a start's receive view keeps
the reserve from data use, and its data capacity is that figure less
the buffers retired since, and no less than zero. A retirement only
lowers that capacity, so the load refuses only what the driver's build
refuses wherever a start reaches it. The driver's build keeps
the predicate over the view itself, as `DriverError::Boxes`, and each
engine client keeps its own check behind it, so boxes that passed the
load are still refused there where a retirement took their room.

What a caller sees, for a value whose one fault is this bound:

- The Rust start returns `StartError::Config` for such a value, with no
  stage run and the start unspent, so the corrected value starts in the
  same process. Before, it would have returned `StartError::Stage` at
  `Driver` where the start reached that stage.
- `Config::engine_bytes_needed` runs the same checks, so it refuses such
  a value where it answered a size.
- The client program `kestrike-client` ends such a start ahead of every
  stage: its end record's `failed` reads `unstarted` where it would have
  read `Driver` behind a start that reached that stage.
- The C start returns `KESTRIKE_START_CONFIG_CLIENTS_FETCH_BOXES` (126)
  where it would have returned `KESTRIKE_START_STAGE_DRIVER` (218) behind
  a start that reached the driver's stage, which takes a bound device
  and every stage ahead of the driver's, and
  `KESTRIKE_START_CONFIG_MAPPINGS` (109) on a host with no bound device.
  The number
  stood: the C start numbers a refused configuration by
  the field name of its refusal, and `clients.fetch.boxes` had 126. No
  number, no layout row, no exported name and no version of the C
  interface changes.

A value with a second fault kept and keeps the answer of whichever check
or stage refuses it first: a check of the load that stands ahead of the
boxes together still wins, and one that stands behind them, as the
entries' room, won before and loses to the boxes now.

Reason: a refusal behind the native stages spends the process's one
start, so a caller that corrected its boxes could not start again in its
process. On a host with no bound device a record with this one fault
read 109, and 123 with an `engine_bytes` of zero, the answer that says
that the load passed every other check: the load did not judge the
bound.

This replaces one sentence of the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "A hosted start refuses too few
fetch boxes at configuration load": "The boxes' upper end, the receive
pool's data capacity, needs the receive view and stays the request
driver's build's to refuse." The view is needed for the retired buffers
alone.

It also ends one clause of the entry of 2026-12-30 there that opens "A
start of `kestrike-client` serves its one slot over the owners its
`--peer` words name", the clause by which a start of two owners needs
"at its driver's stage a receive pool whose buffers beyond the reserve
hold the fetch boxes of both clients, 32 for each of the `--slots` at
each owner". Such a start needs that pool ahead of every stage: the load
holds the boxes of both clients to the pool's count less the reserve.
The driver's build still judges the live view at its stage, so what a
retirement took is refused there. The rest of both entries stands.

## What was not taken: an upload retry interval of zero

A client's `upload.retry_us` of zero is decided by the configuration
alone as well, by `ClientConfig::check_retry_intervals`, and stays the
engine client's to refuse at the start's driver stage, with the start
spent. No field name of `ConfigError::field` is the upload interval's,
and no number of the C start states that refusal: 115 is the fetch
interval's, and 120, the silence floor's, is held at or above the larger
interval and so passes zero. A check at load would add a field name, and
by the rule of [the C interface's guide](../agents/c-interface.md#changing-the-interface)
a new name takes the next free number, 127, a row of the `abi` target's
table and a move of the interface's version from 6 to 7. The guide's
section "A first program" names the bound among those that a first
answer on a host with no device does not cover.

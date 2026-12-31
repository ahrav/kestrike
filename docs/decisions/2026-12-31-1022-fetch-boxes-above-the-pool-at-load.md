# 2026-12-31. A hosted start refuses too many fetch boxes at configuration load

A hosted start refuses clients whose `fetch.boxes` together stand above
the receive pool's count less `dataplane.reserve` at configuration load,
ahead of its reservation, as `ConfigError::Boxes`, naming
`clients.fetch.boxes`. The request driver's build refused them before,
at the start's driver stage, behind every native stage and with the
process's one start spent.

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

The load refuses only what the driver's stage refuses on every host. A
start's receive view keeps the reserve from data use, so its data
capacity is the pool's count less the reserve, less the buffers retired
since. A retirement only lowers that capacity. The driver's build keeps
the predicate over the view itself, as `DriverError::Boxes`, and each
engine client keeps its own check behind it, so boxes that passed the
load are still refused there where a retirement took their room.

What a caller sees:

- The Rust start returns `StartError::Config` for such a value, with no
  stage run and the start unspent, so the corrected value starts in the
  same process. It returned `StartError::Stage` at `Driver` before.
- `Config::engine_bytes_needed` runs the same checks, so it refuses such
  a value where it answered a size.
- The client program `kestrike-client` ends such a start ahead of every
  stage: its end record's `failed` reads `unstarted` where it read
  `Driver`.
- The C start returns `KESTRIKE_START_CONFIG_CLIENTS_FETCH_BOXES` (126)
  where it returned `KESTRIKE_START_STAGE_DRIVER` (218) on a host with a
  bound device and `KESTRIKE_START_CONFIG_MAPPINGS` (109) on a host with
  none. The number stood: the C start numbers a refused configuration by
  the field name of its refusal, and `clients.fetch.boxes` had 126. No
  number, no layout row, no exported name and no version of the C
  interface changes.

Reason: a refusal behind the native stages spends the process's one
start, so a caller that corrected its boxes could not start again in its
process. On a host with no bound device the same record read 109, and
123 with an `engine_bytes` of zero, which says that the load passed
every other check: the load did not judge the bound.

This replaces one sentence of the entry of 2026-12-26 in
[Decisions](../DECISIONS.md) that opens "A hosted start refuses too few
fetch boxes at configuration load": "The boxes' upper end, the receive
pool's data capacity, needs the receive view and stays the request
driver's build's to refuse." The view is needed for the retired buffers
alone.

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

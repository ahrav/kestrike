# 2027-01-02. Two rules hold again as they were written

Where a landed change replaced a sentence of `verification/obligations.json`
with a weaker one, the older sentence stands again, word for word. The code
gives way to it, or the sentence stands with a notice that names where the
code does not keep it. Each section below is one such sentence.

## The causes of a refused GET

The record `each-get-refusal-counts-once-by-status-and-cause` said that
every `RequestPressure` refusal increments exactly one of `busy`, `peer` and
`table`, the three summing to the `RequestPressure` count. The landing of
22 December 2026 that holds the live GETs to the read-backed count added a
fourth cause, `reads`, and the sentence then named four causes and their
sum. A caller that added `busy`, `peer` and `table` of the public
`ServeReport::refused_pressure` no longer got the count.

What comes back: the sentence, and the sum. `ServeCore::get` in
`crates/kestrike/src/net/serve.rs` counts a GET refused at the read-backed
count under `table` and, beside it on the same turn, in `reads`. `reads` is a
part of `table` and no fourth cause, so it never exceeds `table`. The record
says so in one clause behind the older sentence, and `PressureRefusals` and
`ServeReport::refused_pressure` say it in their documentation.

What stays: the read-backed count, which GET is refused at it and with which
status, and every count that leaves the process. Three places state the
refusals with `reads` in a field of its own, and each states `table` less
`reads` as its `table`, so each refusal stands in one of its counts as
before:

- the owner's entry of the host report, `GetRefusals::of` in
  `crates/kestrike/src/failover/report/observed.rs`, whose contract words
  `entries.get_refusals.table` as the refusals at a request table with no
  free slot;
- the line `get-refusals`, `refusal_line` in `crates/kestrike/src/host/serve.rs`;
- the measuring cell's record of the owner's refusals, `counted` in
  `crates/kestrike/src/storage/device/spdk/hardware_tests/cell/shipped.rs`,
  which a load adds up and holds to its clients' count. There the
  subtraction is checked: a serve report whose `reads` stands above its
  `table` ends the cell's life with an error that names both counts, in the
  place of a record.

The two entries of 2026-12-30 on report schema 16 in `DECISIONS.md` name six
causes of the report's `get_refusals`, of which `reads` is one. They stand as
they read: the report states six counts, and a refusal stands in one of them.
The entry of 2026-12-21 that extends HOST-GATE and the entry of 2026-12-25 on
the charge of a live GET name the refusal at the read-backed count and no
count of causes; they stand as well.

The record `get-admission-holds-the-live-gets-to-the-read-backed-count` says
that a GET the namespace has room for is refused `RequestPressure` "under the
cause reads". Its words stay as they are: `reads` counts that refusal still,
and the record of the causes says what `reads` is.

## The path attribute in a binary's source

The record
`kestrike-gains-no-dependency-and-no-binary-names-a-mutating-adapter` said
that a binary source with a `path` attribute fails the walk of the adapter
rule. The landing of 25 December 2026 made the walk follow one form of the
attribute in a source of every binary, since one program needs it: the
end-to-end benchmark's `kestrike-end-to-end`, which takes files of the tools
crate by path. A second binary could then take a file by path and pass.

What comes back: the sentence, at its place in the record, and the refusal
for every binary but that one. In a source of any other binary a `path`
attribute in any form is a finding that names the source and the attribute's
line (`crates/kestrike/src/clients_closed_tests.rs`).

What stays, and is marked: directly behind the sentence the record reads
NOT KEPT for the sources of `kestrike-end-to-end`, whose root the guard names
by the `path` of its `[[bin]]` table in `crates/kestrike/Cargo.toml`. In that
root and in each file the walk reaches from it, the guard follows the one
form as it did, with each check on the form and on its FILE, and reads each
file so named as a binary source. What the rule is for holds through those
files: no binary names a listed mutating adapter.

The entry of 2026-12-22 in `DECISIONS.md` on the rule scan's corpus speaks of
another reader, the rule catalog's, and stands as it reads.

## The register

Each record whose sentence stands again has its `contract-change` row in
`verification/intake/`. No row of the kind `disagreement` is added: each
older sentence is the one that holds.

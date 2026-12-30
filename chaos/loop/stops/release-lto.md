# Stop: link-time optimization in the release profile, and the fifteen runs of record go stale

Receipts of record, read at `de39415726eb` on 2026-12-29.
Request: approve one exact diff over three frozen files, and name the run and receipt pairs
a session may retire, fifteen pairs with 34 receipts, for one make of those runs under new
run ids. This note stands ahead of the commit that holds the change, as step 1 of "When the
receipts of record are made again" of `docs/agents/chaos.md` asks, at a tip that holds no
line of the change.

## The change

The diff has the SHA-256
`f99c7e5990a432cb492b5c7f0f8254cee4544de70dbe76ad4365f18b4e58285c`. It is a patch file and
no commit. It applies to `280c1fb55883` and to `de39415726eb` unchanged.

| Row | File | What changes |
| --- | --- | --- |
| 1 | `Cargo.toml` | `lto = "fat"` in `[profile.release]`, with the comment above that profile. Every release build of the workspace optimizes all crates of a program or a shared library together at link time |
| 2 | `Cargo.toml` | `debug = "line-tables-only"` in `[profile.dev.package.kestrike-tools]`. The tools binary, which holds the harness and the judges, carries line tables and no other debug information |
| 3 | `crates/kestrike-tools/src/json.rs` | One comment: the nesting bound of `write` is stated for a build at optimization level 0 |
| 4 | `crates/kestrike-tools/src/process.rs` | One comment: what the instant beside a capture's output says |

Row 1 is the change this note is named for. Rows 2 to 4 waited for the next change of the
frozen files and come with it, so that one make of the runs serves all four.

Outside the frozen paths a commit of its own goes ahead of the diff. It holds each lane and
tool that builds a test target of the module tree under the release profile to today's form,
by `CARGO_PROFILE_RELEASE_LTO=false`.

No ledger row, scenario row, status, judge rule, check, control, threshold, run or receipt
changes with the diff.

`chaos/approval-policy.md` names a change to the non-test build of `kestrike`,
`kestrike-aws` or `spdk-sys` as a stop of its own. Row 1 changes no source line of the
three and changes the machine code of their release builds, so the answer covers that item
as well.

## What the change makes stale

The build script's `CHAOS_INPUTS` names the workspace's `Cargo.toml`, and its `CHAOS_FILES`
names `src/json.rs` and `src/process.rs`. The build digest of each chaos judge and of the
harness covers them, so on a tree that holds the change every run receipt reads
`stale-receipt`: the 34 receipts of the fifteen runs. Row 1 alone has the same effect.

| Run | Receipts |
| --- | --- |
| `upload-live-1228` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `upload-corrupted-1228` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `cluster-live-1228` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `cluster-stale-read-1228` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-upload-1-1228` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-upload-2-1228` | `ks-bound-record-passes-its-checks`, `ks-upload-no-fault` |
| `record-cluster-1-1228` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `record-cluster-2-1228` | `ks-bound-record-passes-its-checks`, `ks-cluster-link-faults`, `ks-get-not-older-than-collected` |
| `reach-live-1228` | `ks-reach-required-events`, `ks-required-events-reached` |
| `reach-control-1228` | `ks-reach-required-events`, `ks-required-events-reached` |
| `ordering-live-1228` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `ordering-premise-unmet-1228` | `ks-ordering-controls-caught`, `ks-ordering-figure` |
| `closed-owner-live-1-1228` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-live-2-1228` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |
| `closed-owner-open-fill-1228` | `ks-closed-owner-admits-no-fill`, `ks-no-fill-admitted-after-close` |

The five fence receipts under `chaos/receipts/fences/` bind no build digest and stay as they
read. The guide has every fence probed again at the reviewed commit, since the probe is
built from the tools crate.

## What the runs would test anew

The harness, the judges and the simulated worker are built under the dev profile, which
row 1 does not reach. `campaign` is the one release build in a run, so its machine code
changes with row 1. A sweep lasts a fixed time, so a faster or slower `campaign` changes how
many runs a sweep counts, and the judges hold those counts to floors. No run of a scenario
was made with a `campaign` built with the key. The fifteen runs made again are the check of
that.

## The route

An edit under `frozen_paths` waits for a sitting of three judges, of two model families or
more, that approves its exact diff by name (`chaos/approval-policy.md`, "Stops for the
owner"). No run starts from the changed tree before the sitting has approved, and no tip
that holds a stale receipt is pushed.

## Options

1. **The diff lands behind its sitting, and the fifteen runs are made again once.** They are
   made under new run ids on one archive built at a head that holds the change, behind the
   session fence check, and the fifteen pairs above leave the tree in the commit that adds
   their replacements. Each remade receipt is read against the verdict of the receipt it
   replaces. A verdict that differs stops the retirement and goes back to the sitting. Undo:
   revert the merge, which makes every receipt written under the changed build stale in
   turn, and restore the retired pairs from the commit before their removal.
2. **The change waits, and nothing goes stale.** A release build keeps today's form. Each
   row of the diff waits for the next change of the frozen files. Undo: nothing to undo.

## Recommendation

Option 1. The gain is on the owner's own thread, and one make of about two hours serves
every row. The diff is the sitting's to approve, and the fifteen pairs are the owner's to
name for retirement, or the named delegate's. Filing this note retires no pair, starts no
run and puts no edit of a hashed frozen path on a pushed tip.

## Answer, added on 2026-12-29

Entry Q687 of 2026-12-29, the answer of the sitting on the exact diff, ruled at 17:51Z of
that day, given in the owner's place under the authority that
`chaos/loop/stops/closed-owner-admits-no-fill.md` states under "The authority". Its words
on the diff and on the pairs:

> Option 1, three of three judges of two families, on the exact diff with SHA-256
> `f99c7e5990a432cb492b5c7f0f8254cee4544de70dbe76ad4365f18b4e58285c`. It is approved by name
> for the freeze, and the answer covers the policy's own stop on a change of the non-test
> build of `kestrike`, `kestrike-aws` and `spdk-sys`. The fifteen run pairs that end
> `-1228`, with their 34 receipts, may leave in the commit that adds their replacements.

The pairs are the fifteen of the table under "What the change makes stale". The answer
names no other pair.

Its conditions, in short. The three files hold the diff's base ahead of it. The commit that
holds the lanes' test builds to today's form lands with it. The fifteen runs are made on one
archive of one commit, with a `campaign` built with the key, behind the session's fence
check and the five fences probed again; the ordering control's pair has its own changed
archive of that commit, as the guide asks. Each of the 34 replacements gives the verdict of
the one it replaces, and one that differs stops the whole retirement. The suites of the
storage, network, cell, AWS and C parts and of the library pass under the release profile
with the key; a red case is excused only where the same case is red in the same way at the
same commit without the key. The change lands behind the last counted measurement of the
earlier build and ahead of the first of the final set, and no series joins the two builds.
The scan of the memory barriers passes on release builds with the key on aarch64 and on
x86-64, each beside its control without the key.

## The first make stopped, and the answer of 29 December on how the runs are made

The first make stopped at its ninth run of fifteen, as the conditions above ask. The receipt
`ks-required-events-reached` of `reach-live-1229` read `broken` where the one of 28 December
reads `held`: no run of the profile `cluster-pressure` met the event `refused`. The other 21
receipts of the nine runs gave the verdict of the receipt they stand against. Two sweeps
beside the harness showed that the loss follows the workers and not this change. Workers of
28 December meet the event under a `campaign` built with the key, and workers of 29 December
miss it under one built without. The nine runs retired nothing and stand in no commit.

Entry Q692 of 2026-12-29, two of three judges, given under the same authority, sets two
conditions anew and leaves the others as they stand:

- **The lost event comes back first,** as a change of its own with its own judges, by a GET
  that the owner itself refuses. Entry Q694 of the same day approved that change by its
  exact diff, SHA-256 `b2ddcad49d3f7f17bb224b4ae4b0505b31043292e00351c1f38680c2ae48a2f4`.
- **Each of the fifteen runs is made twice on one host,** first with a `campaign` built
  without the key and then with one built with it, on one archive of workers. Each of the 34
  receipts with the key is held against its partner without the key and against the receipt
  of 28 December. A verdict that differs from either stops the whole retirement. Nobody
  makes a run again to reach agreement. Only receipts with the key replace others.
- **The memory barriers are read again at the candidate that lands.** On aarch64 the scan
  passes at its four sites with the key and in the control without it. The scan reads no
  x86-64 file, and the module that calls the four functions is built for aarch64 alone. So
  on x86-64 the two attributes that say so are widened in a scratch copy, and the machine
  code of the four functions is compared between the two builds, instruction by instruction.
  Four test cases that call them run on both kinds, with the key and without.

## What came of it, 30 December 2026

- **The runs.** The fifteen pairs were made from 23:20Z of 29 December to 00:56Z on one
  host, at `1ea8420fa242`, the change with its five fence receipts. The two runs of a pair
  read one archive: fourteen pairs the live archive, and the ordering control's pair the
  archive with that control's change. Each of the 34 receipts with the key gives the outcome
  of its partner without the key and of the receipt of 28 December: 28 `held`, five `broken`
  and one `invalid`, the six in the controls. The log's entry of 00:55Z holds each row and
  each count, and the fifteen `-1228` pairs left in the commit that adds their replacements.
- **The suites under the release profile with the key,** at a form of the change that
  differs from `ef8b7dc21107` in one recording of the tools crate, which none of these
  suites reads. 30,957 cases of the storage, network, cell, failover, AWS and C suites and
  of the library passed, and three failed. The three are those of
  `storage::remove_pool_gate_tests`: each plants an overflow, which a release build does not
  raise, and each is red in the same way without the key.
- **The memory barriers,** at `ef8b7dc21107`, the change ahead of its fence receipts. On
  aarch64 the scan passes at its four sites with the key and in the control without it. On
  x86-64, in a copy whose two attributes let that kind build the callers' module, the
  machine code of the four functions is the same in the two builds, instruction by
  instruction, with each constant and offset compared. That half is a comparison and no
  scan. It says nothing of the places where the product inlines those functions, and neither
  does the scan. The four test cases that call them pass on both kinds, with the key and
  without.

//! The rules of the hit-latency gate and the inputs they read.
//!
//! # The commands
//!
//! [`run`] judges the open-loop hit-latency qualification from hardware-lane receipts through the
//! commands `check`, `schedule` and `judge`. The predeclared qualification is the `qualification`
//! object of the manifest at [`MANIFEST`], so every lane receipt's `manifest_sha256` binds the
//! protocol it ran under, and `judge` credits a run only through
//! [`crate::hardware_lane::judge_profile`] under the current manifest digest, and only beside the
//! files of that run, which [`crate::hardware_lane::judge_run_files`] reads from the directory
//! of each receipt. For a help request,
//! [`run`] returns 0 once it has written the help text, the manifest unread and each file as it
//! was. For
//! any other arguments that parse, [`run`] first reads the manifest with [`read_document`], which
//! checks the whole manifest with [`crate::hardware_lane::check_manifest`]. `check` checks the
//! qualification with [`check`] and prints the open items that keep a judgment from passing.
//! `schedule` prints the campaign id and the workload seed every run of a declared cell uses, then
//! the cell's run order. `judge` writes a receipt whose `verdict` is `pass`, `fail`, `inconclusive`
//! or `handoff`, and [`run`] returns 0 for `pass` and 1 for any other verdict. [`run`] returns 2
//! and writes no receipt for a refused input: a usage fault, a malformed manifest, obligation
//! catalog, campaign file or run coordinate, or a failed receipt write; a file already at
//! `--output` stays as it was, so where `judge` judges a campaign and its
//! `--output` is neither empty nor exactly `--`, only an exit
//! of 0 or 1 shows that the file is this invocation's receipt. [`run`] returns 120 where a write of
//! standard output or standard error fails. A malformed, unreadable or unbound lane receipt or
//! samples file makes only its cell inconclusive, with the refusal as the cell's reason.
//!
//! # The gate receipt
//!
//! The gate receipt holds the envelope [`ENVELOPE`], `manifest_sha256`, `campaign_sha256`,
//! `judge_sha256`, the campaign id, revisions and seed, the open items, the cell results as
//! `cells`, the campaign's own reasons as `reasons` (its blocker, each repeated run identity, the
//! cells on another identity and each safety gap), the pacing selection, the recovery result, the
//! preservation handoff when there is one, and the verdict. `cells` keys a cell's result by its
//! workload, phase and share joined by `/`. [`judge`] inserts the declared cells' results first and
//! the results for cells outside the manifest next; the written receipt sorts its keys. A later
//! cell with the same key replaces the earlier result, and the receipt and every rule below that
//! reads the results use the replacement. The verdict of a declared cell outside the pacing phase
//! enters the campaign's verdicts before that replacement and stays there, and the outside cell adds
//! its own `inconclusive`.
//!
//! A cell judged run by run lists, as `bound`, the host instances and volumes bound from each run
//! [`admit`] returned, up to the cell's first refusal: a run whose predecessor check then refuses it
//! is bound, and a role-binding fault keeps the ids bound before the faulting role. The cell lists
//! the run ids and samples digests as `runs` where every run is admitted and the cell's judgment
//! returns; a refusal that follows a run's admission, as a wrong predecessor or two runs that hold
//! the same sample lines, leaves `runs` out.
//! [`judge`] records the `campaign_sha256` and `judge_sha256` its caller passes, null for an absent
//! campaign digest. [`run`] passes the SHA-256 of the campaign file's bytes and the hit gate
//! judge's build-time digest, [`crate::judges::digest`] of `hit_gate`: the SHA-256 of one line per
//! production file of `src/hit_gate/` in ascending byte order of the paths, each line the file's
//! SHA-256, two spaces, the path `src/hit_gate/<file>` and a line feed.
//!
//! # The campaign file
//!
//! The campaign file is a JSON object the campaign driver writes. Receipts bind the campaign id,
//! revisions and runs; the safety object is the driver's own statement, which [`safety_gaps`]
//! checks for completeness, for consistency with the campaign id, and against the host instances
//! and volumes the admitted runs' receipts bind. Which ids are standing,
//! and the object's teardown and residue lists, come from the driver's declaration.
//!
//! - `campaign`: `hit-gate-` and the seed in 16 hexadecimal digits, as [`campaign_id`] writes it
//!   and `schedule` prints it. Each run's lane episode is the interface's `run_identity` rendered
//!   with the campaign id, and the receipts bind that episode. One manifest and revision pair
//!   therefore has one campaign, and a retry of a campaign with the same manifest and revisions
//!   takes a reviewed manifest change that alters the digest. The hardware lane's sweep refuses an
//!   episode whose log its observer directory holds, a directory its caller names; the driver
//!   attests that each run identity ran once. A run whose identity repeats an earlier run's adds a
//!   reason and an `inconclusive` verdict to the verdicts [`worst`] combines.
//! - `main`, `candidate`: the pinned main and candidate revisions, distinct non-empty texts; every
//!   receipt of an arm must name its arm's revision.
//! - `safety`: `tag` {key, value = campaign}, `owner`, `budget_usd`, `deadline` (a UTC calendar
//!   second, `YYYY-MM-DDTHH:MM:SSZ`, as [`safety_gaps`] reads it), `teardown_on_failure` true,
//!   `preexisting` (the ids the campaign must
//!   leave untouched), `resources` (each {id, tags}, whose tags map the tag key to the campaign id
//!   and `owner` to the safety `owner`), `teardown` (ids), `standing` (the ids of the hosts and
//!   volumes the campaign runs on from earlier infrastructure, an empty list when it created them
//!   all) and `residue` (the ids residue verification found, an empty list when none); every id is
//!   a non-empty text. The receipt lists each safety gap as a reason.
//! - `runs`: a list of {workload, phase, permille, block, slot, repeat, receipts, samples?}: the
//!   run's cell and schedule position, the paths of its lane receipts, one per profile role, and
//!   optionally the path of the samples artifact collected from the client host, whose bytes must
//!   hash to the digest the cell printed; without it [`admit`] opens the path the client receipt
//!   recorded as `KESTRIKE_HIT_SAMPLES`. A relative path resolves against the process's working
//!   directory.
//!
//! # The schedule and the samples
//!
//! A gated cell is one workload, phase and publish share. The publish share (`permille`) caps
//! aggregate checkpoint write and readback traffic in thousandths of the qualified volume
//! bandwidth, so the ladder 100, 50, 25 is 10%, 5% and 2.5%; [`declared_cells`] gives each cell
//! outside the pacing phase the share 0. A cell's schedule is `null_blocks` A/A blocks of the main
//! revision, then `blocks` main-vs-candidate blocks. Each block is four positions in ABBA or BAAB
//! order, each position `repeats` runs, and [`check`] holds a cell to at most [`MAX_RUNS`] runs and
//! [`MAX_CELL_SAMPLES`] samples. A run's plan ends at least [`SERVE_MARGIN_S`] seconds before the
//! owner's serving window does, which leaves time for the client's device bring-up and session
//! open, the drain of queued GETs, the samples write and sync, and the quiet GET before the close
//! tail. Each group of blocks takes the two orders in counts that differ by at most one, in the
//! order that [`schedule`] shuffles under the campaign seed and the cell. The campaign seed is the
//! first 16 hexadecimal digits of the SHA-256 of the manifest digest and the two revisions
//! ([`campaign_seed`]), and it determines both the block order and the workload seed.
//!
//! Every run is one lane episode with one credited receipt per profile role, and its client receipt
//! binds the run's samples file by the SHA-256 that its `hit-gate` observation printed. The samples
//! file must hold exactly the protocol's request count of lines after its header, which
//! [`bound_samples`] checks on the raw bytes before it parses the header or any sample. The header
//! must carry the manifest's workload, records and weights, the offered rate, the request count and
//! the derived workload seed; each sample's intended send must follow the fixed-interval arrival
//! schedule from the first one, and its record must be the seeded draw ([`draw`]) for its index. A
//! run's `previous` header field names the digest of the samples file of the run before it in the
//! cell's schedule order, `none` for the first, and two runs of a cell must hold different sample
//! lines.
//!
//! # The hardware
//!
//! A run's receipts must bind its hardware and route. Each role's mappings file must have the
//! digest at its case's end that the lane read before it spawned the case. The case holds the state
//! directory's bind lock while it runs, which keeps `kestrike-bind` from republishing the file. A
//! plain write that restores the same bytes before the case ends leaves the two digests equal, so
//! the file's constancy outside the lock rests on the driver's statement, as the safety object
//! does. The roles run on distinct host instances, each role's mappings file records its own ENI
//! address in each of its cases, each role other than the client records a bound volume, the
//! client's `KESTRIKE_PEER` is each other role's address, and each other role's `KESTRIKE_PEER`
//! lists the client's address alone, so the samples were routed to the credited owner while it
//! served that one client. Across the runs of a cell, each role keeps its host instance, volumes,
//! PCI functions and ENI address, and the runs share the toolchain and the client plan, the runs of
//! each revision one dependency set, and every run must have built under the qualification's
//! `build_environment`, which pins the Cargo profile's optimization level ([`OPT_LEVEL`]). The
//! cells whose judgment returns, each with every run admitted, must match on each role's host
//! instance, volumes, PCI functions and ENI address, on the toolchain and on each revision's
//! dependency set across the campaign; where they differ in any of them, the campaign gains a
//! reason and an `inconclusive` verdict. A cell refused after its runs are admitted, as one whose
//! two runs hold the same sample lines, carries no identity, and the comparison passes over it. A
//! cell's identity holds the toolchain under `toolchain` and the revisions' dependency digests under
//! `dependencies`, beside each role's hardware under the role's name. `unreserved` refuses a role
//! of either name: [`check`] calls it for each role of the qualification's profile, and [`admit`]
//! for each receipt's role.
//!
//! # The latencies
//!
//! A sample is `[intended_us, attempted_us, admitted_us, end_us, record, stratum, source]`
//! ([`Sample`]): its intended send, the first client pass at or after it, the pass at which the
//! client admitted the GET, and its end. A sample's latency is its end minus its intended send in
//! whole microseconds ([`latency_us`]), so queueing behind the client's slots counts. The gate
//! pools the hits of the run's routed owner, its header `source`; samples tagged with any other
//! source are residual traffic, which [`arm_stats`] counts by stratum apart from the pooled
//! figures. The idle phase's activity interval is the whole run. [`check`] requires a non-empty
//! `blocked` reason of every other phase, and the cells of a blocked phase stay inconclusive.
//!
//! For each block, [`compare`] computes one observation d = (Q(B1) + Q(B2) - Q(A1) - Q(A2)) / 2 for
//! each gated quantile, where Q is the quantile of one position's pooled repeats, so an additive
//! drift linear in position cancels in either order. A position with fewer than the protocol's
//! `position_hits` routed-owner hits leaves its block missing. The uncertainty band is the widest
//! |d| of the A/A null blocks; under exchangeable null blocks a further null block exceeds it with
//! probability at most 1 / (null_blocks + 1), and [`check`] holds the protocol's `band_coverage` to
//! at most null_blocks / (null_blocks + 1). The band applies to the candidate blocks on the
//! assumption that they share the null blocks' noise: it is the campaign's measured A/A spread,
//! which correlated EBS tails can exceed. The comparison is inconclusive where a declared block is
//! missing, where the count of null or of candidate contrasts differs from its declared count, where
//! there is no band, or where the band exceeds the tolerance. Otherwise it passes when every
//! candidate block's d plus the band is at most the tolerance, fails when every candidate block's d
//! minus the band exceeds it, and is inconclusive for any other spread.
//!
//! # The verdict
//!
//! A cell's verdict ([`judge_cell`]) takes measurement validity first. A run in which any request's
//! first attempt comes more than the protocol's `max_lag_us` after its intended send is
//! generator-limited, and its cell is inconclusive whatever its latencies show. The wait from the
//! first attempt to the admission is time behind the client's slots; it stays in the latency, and
//! each arm reports its p99 and maximum over the arm's routed samples, in milliseconds, as
//! `pooled_wait_p99` and `wait_max`. Otherwise two bounds bind on the
//! candidate arm whatever the comparison says. The quantiles cover hits only, so a GET the owner
//! refuses or misses, or one the client times out, leaves them; the protocol's `max_non_hits` is
//! the most routed-owner samples other than hits that an arm may pool over the candidate blocks,
//! and a candidate arm past it fails the cell however many hits it pools. The absolute workload
//! ceilings bind once the candidate arm pools `min_hits` hits over the candidate blocks: its pooled
//! p90 below `p90_ms` and p99 below `p99_ms`, where [`check`] holds `p90_ms` to at most 1 ms and
//! `p99_ms` to at most 3 ms, or 5 ms for a workload other than [`NOMINAL`] that declares
//! `large_object`. A breached ceiling fails the cell. Otherwise an arm short of `min_hits`, or a
//! main arm past `max_non_hits`, leaves the cell inconclusive, and [`worst`] of the comparisons
//! gives the verdict of the rest.
//!
//! Pacing ([`pacing`]) takes the manifest's publish-share ladder in order: it selects the first
//! share at which every workload's publish cell passes, moves to the next share only after a failed
//! gate, stops inconclusive at a share without a verdict, and returns the publish path's
//! architecture as the blocker when every share fails. The verdicts of the declared publish cells
//! enter the campaign's verdicts only through this selection, and a cell outside the manifest, of
//! any phase, adds its `inconclusive` to them directly. Recovery is inconclusive: [`check`]
//! requires the manifest's recovery object, which predeclares its bounds, to name its blocker, and
//! [`judge`] writes that blocker as the recovery result's reason and adds an `inconclusive`
//! verdict. A failed preservation qualification makes the verdict `handoff` whatever was measured.
//! A missing declared cell is `inconclusive`. A cell with a missing block and no generator-limited
//! run fails where
//! the candidate arm breaches a ceiling or the non-hit bound, and absent evidence leaves the cell
//! `inconclusive` where no candidate bound fails. A safety gap adds a reason and an `inconclusive`
//! verdict. [`worst`] combines the verdicts: `handoff`, then
//! `fail`, then `inconclusive`, and `pass` only where there is a verdict and every one is `pass`.

mod admission;
pub(crate) mod binding;
mod campaign;
mod cell;
mod command;
mod constants;
mod documents;
mod generator;
pub(crate) mod judgment;
mod number;
pub(crate) mod parse;
mod qualification;
mod read;
mod refusal;
#[cfg(test)]
pub(crate) mod run_support;
mod safety;
pub(crate) mod statistics;
#[cfg(test)]
pub(crate) mod test_support;
mod tree;
mod write;

pub use admission::{Admitted, Lane, admit};
pub use binding::{Bound, bound_samples};
pub use campaign::{Counts, Position, campaign_id, campaign_seed, draw, schedule};
pub use cell::{compare, judge_cell, pacing, worst};
pub use command::run;
pub use constants::{
    ADMITTED, ATTEMPTED, DIGEST, DigestPattern, END, ENVELOPE, GAMMA, GATED, HEADER_KEYS, INTENDED,
    MANIFEST, MAX_CELL_SAMPLES, MAX_REQUESTS, MAX_RUNS, NOMINAL, OBLIGATIONS, OPT_LEVEL, PHASES,
    PROTOCOL_COUNTS, PROTOCOL_KEYS, QUALIFICATION_KEYS, QUANTILES, READ_LIMIT, RECORD, RUN_FIELDS,
    SAMPLES, SERVE_MARGIN_S, SOURCE, STRATA, STRATUM, SamplesPattern, U64,
};
pub use documents::{ObligationIds, obligation_ids, read_document};
pub use judgment::{judge, render};
pub use number::{integer, positive};
pub use parse::{parse, parse_unique};
pub(crate) use qualification::{RECORDS, unreserved};
pub use qualification::{check, declared_cells, revisions, undeclared};
pub use read::{Form, open_file, read_file, read_open};
pub(crate) use read::{Seen, Watch, absent, noted, placed};
pub use refusal::{Kind, Refusal};
pub use safety::safety_gaps;
pub use statistics::{
    Arm, Run, Sample, Stratum, arm_stats, hit_latencies, lag_us, latency_us, microseconds, ms,
    quantile, routed, wait_us,
};
pub use tree::{TREE_DEPTH, TREE_ENTRIES, plain_tree};
pub(crate) use write::write_at_mode;
pub use write::write_receipt;

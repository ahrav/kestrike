//! The module assembles warm-recovery acceptance by failure class and evidence kind from the
//! receipts the existing judges derive. [`run`] exposes the commands `check` and `judge`.
//!
//! # The record
//!
//! The record is `verification/measurement/acceptance.json` ([`RECORD`]). It pins the parent
//! specification and contract by the frame's body digests and ticket `#142` by
//! `{issue, body_sha256}`, the committed frame, statistics and policy by their versions and digests
//! and the bytes of the sizing worksheet, and holds:
//!
//! - `columns`: [`COLUMNS`], each mapped to properties of [`PROPERTIES`].
//! - `sources`: each evidence source, one receipt identity: its issue (a ticket `#N`, or an issue
//!   [`ISSUES`] names), its evidence kind (a frame evidence kind), its judge, the classes and columns
//!   it may credit and, for an `obligation` source, its catalog records and, for a model source, the
//!   `verification/quint/expected.json` ([`QUINT`]) case families those records name; the model
//!   source of the issue `#122` names [`FAMILIES`]. An `obligation` source is model evidence of
//!   Quint records, simulation evidence of [`JOBS`] records or store evidence of non-Quint records
//!   whose catalog property names [`STORE`].
//!   [`recovery_packages::judge`](crate::recovery_packages::judge) judges a `package` source and
//!   [`measurement_frame::report`](crate::measurement_frame::report) a `comparison` source, both
//!   hardware.
//! - `classes`: each failure class: its frame class (null when the frame measures no stratum of it),
//!   `cold`, its manifest package, its meaning, its citations `source:item` by evidence kind and
//!   column, and `unrun`, the reason for each uncited evidence kind. An item is a catalog record id,
//!   the package verdict a column reads (`residuals` for conservation), or a comparison row
//!   `field/stratum` whose field [`ROWS`] lists under the column.
//! - `retention`: S at the certified cut and frontier, its terms, the four eligible exclusions
//!   ([`EXCLUSIONS`]) and the outcomes that never satisfy preservation ([`NEVER`]).
//! - `quantitative`: the policy family members each column scores.
//! - `reopen`: the store-restore reopen claim with the records of the owner's store source it
//!   requires for namespace and coverage.
//! - `excluded`, `unrun`, `assumptions` and `properties`: the separately owned classes with their
//!   owners, the unmeasured domains, the assumptions every verdict rests on by identity
//!   ([`ASSUMED`]), and the frame's P-N-341 entry.
//!
//! # `check`
//!
//! [`context`](fn@context) validates the frame, statistics, policy, revision log, manifest
//! qualification and packages through their owning judges, and refuses a catalog that repeats a
//! record id. The frame's check builds the source lister with Cargo and starts it, so both commands
//! need the Rust toolchain. [`check`] rejects the record at the first rule it breaks:
//!
//! - the record's pins match the committed records, and its sizing pin the worksheet's bytes;
//! - its columns together map every property of [`PROPERTIES`];
//! - its parent digests are the frame's, and its ticket pin is `{issue, body_sha256}`;
//! - each source's judge produces evidence of the source's kind;
//! - each citation stands under its source's kind (P-N-341: a hardware cell takes hardware
//!   sources alone);
//! - a class cites sources whose classes hold it, its own package, whose manifest class is the
//!   class, and comparison rows of its own frame class among the frame's row classes, each under a
//!   column that [`ROWS`] lists for the row's field;
//! - each citation list holds at least one entry, each entry once;
//! - the classes' frame classes are those of [`FRAMES`], which holds every frame class of the
//!   measurement frame, and every manifest package has a class;
//! - each obligation source credits either the cold control or warm classes exclusively;
//! - each catalog record stands in one source;
//! - together, the classes and reopen requirements cite every source, every record's id stands as
//!   the item of a citation or under a reopen requirement, and the cited sources quote a receipt of
//!   each issue of [`ISSUES`] under its evidence kind;
//! - a class is cold exactly when its frame class is the volume-loss control, and one class is
//!   cold;
//! - retention citations stand in warm classes alone, and the cold refill in the cold class alone;
//! - a warm class whose hardware retention cites comparison rows cites every retention term's row;
//! - each kind of a class is either cited or unrun;
//! - each source record's job is one its kind admits;
//! - every family case appears in at least one source record, and the Quint manifest holds every
//!   record case;
//! - the retention exclusions are [`EXCLUSIONS`] and the `never` list is [`NEVER`];
//! - the quantitative map covers the policy family once;
//! - the reopen claim requires evidence of both namespace and coverage, and both requirements name
//!   records from a store source of the reopen owner;
//! - the excluded classes keep every manifest exclusion unchanged and the staging owners, and stand
//!   apart from the record's classes;
//! - the unrun domains hold [`UNRUN`] and the assumptions hold [`ASSUMED`].
//!
//! For a record that passes, `check` prints the open gates, the unrun domains, the assumptions and
//! the excluded classes. The gates are the owning judges' open items except the package legs,
//! hit-gate phases and recovery that it lists as unrun domains and requires of those items, the
//! classes without a frame class, the unqualified preservation, the blocked model cases and the
//! store label. The unrun domains are the record's, each class's unrun kinds and uncited kind
//! columns, each manifest package's unrun legs, the hit-gate phases and recovery the qualification
//! blocks, each frame field or stage that is no comparison row, each comparison row that no column
//! of [`ROWS`] reads, and the closed reopen requirements. [`check`] lists the store label among the
//! gates of every record that passes, so every receipt reads `accepted` false.
//!
//! # `judge`
//!
//! `judge` reads an inputs file:
//!
//! - `revision`: the 40-hex commit every piece of evidence must name.
//! - `lanes`: an array of `{job, module, evidence}` entries, each `evidence` naming the directory
//!   that holds that lane's `receipt.json`. [`LaneAdapter::lane`] invokes
//!   `scripts/verify-receipts.py credit` with the lane's job, evidence path, revision, `--receipt`
//!   and `--read-only`, which derives the receipt again from the evidence where the lane recorded it
//!   and judges it at the revision against the committed catalog within [`LANE_TIMEOUT`], writing
//!   nothing. The lane stays uncredited where the evidence path is itself a symbolic link; where
//!   the evidence directory holds, at any depth, a symbolic link, an entry that is neither a regular
//!   file nor a directory, a regular file over [`READ_LIMIT`](crate::hit_gate::READ_LIMIT) bytes, a
//!   directory that cannot be listed, more than
//!   [`TREE_ENTRIES`](crate::hit_gate::TREE_ENTRIES) entries or a directory deeper than
//!   [`TREE_DEPTH`](crate::hit_gate::TREE_DEPTH) levels; where the receipt names an input by an
//!   absolute or `..` path; where the receipt, the catalog or the verifier differs between the reads
//!   before and after the child; where the run names another catalog or Quint manifest; and where
//!   the child prints no report, a refusal that gives the child's exit status and the last line of
//!   its standard error. A lane's identity holds `receipt_sha256`, the SHA-256 of its
//!   `receipt.json`, and `judge_sha256`, the SHA-256 of the verifier's bytes.
//! - `packages`: `{package: campaign file}`.
//!   [`recovery_packages::judge`](crate::recovery_packages::judge) judges each campaign file again.
//! - `comparisons`: `{class: campaign file}`.
//!   [`measurement_frame::report`](crate::measurement_frame::report) reports each campaign file
//!   again; one file may serve several classes, each reading only its own frame class's rows and
//!   outcomes.
//! - `sizing`: an optional inputs file of
//!   [`sizing_worksheet::evaluate`](crate::sizing_worksheet::evaluate), which evaluates the inputs
//!   against the pinned bytes of the sizing worksheet.
//!
//! The judges open each path as given. A citation reads `pass`, `fail`, `inconclusive` or `unrun`
//! with its receipt identity and reason. A catalog record passes when the lane of its job and module
//! judged it and holds no refusal that names it or names no record; a withheld, unjudged or refused
//! record is inconclusive, and one whose job has no lane is unrun. A package verdict passes only from
//! a credited package receipt of the class's own package and class at the revision; a failed rule
//! there fails. A comparison row or member reads the receipt's value for the class's frame class; a
//! pass is inconclusive while the receipt holds a fault or a withheld control. The frame's report
//! credits a retention row only once the always-miss control fails retention.
//!
//! Evidence a judge refuses, or that names another revision, package or class, a patched tree or an
//! unsupported platform (the hardware column's label), is inconclusive whatever it reads. A kind
//! cell is the worst of its citations, `unrun` when every one is or the class cites nothing of the
//! kind in the column; a structural column is the worst over the class's kinds, and an unrun kind
//! keeps it from passing. The cold class's retention reads `not claimed`, and the cold class's
//! quantitative columns drop the warm-only members. A warm class's retention is at most
//! inconclusive while the manifest's preservation qualification is false, as is a quantitative
//! column scoring a member of [`RETAINS`].
//!
//! A quantitative member reads `unrun` without a comparison and `unscored` for a class without a
//! frame class, every row holding a budget (`budget_ms` for F) and reasons; a member other than H
//! passes only with its accepted budget and the policy inputs that define it. H carries `source`, the
//! pinned policy's ceilings and boundary, the qualification digest and the hit gate's receipt
//! identity, and F its separately declared boundary, percentile and `budget_ms`. A quantitative
//! column passes only when every member passes, the policy names a class list, the frame names a
//! population manifest and every envelope value, and alpha and power are accepted. Sizing scenarios
//! join the classes of their frame class as conditional entries with no verdict. The reopen claim
//! reads `open` only when every requirement names records a lane credited, and `closed` otherwise;
//! the receipt reports it apart from acceptance.
//!
//! # The receipt
//!
//! The receipt holds the envelope ([`ENVELOPE`]); the SHA-256 of the record, the inputs file, the
//! manifest, the catalog and the Quint manifest, and the judge digest its caller gives; the parent
//! and record pins, the revision, the population manifest and the statistics' status; the gates,
//! unrun domains, assumptions, excluded classes, retention rule and reopen claim; each judged
//! evidence's identity; per class its columns, its budget row with that row's canonical SHA-256,
//! its H and F rows and its sizing entries; and the verdict, the worst over the classes. `accepted`
//! needs a `pass` verdict and no open gate. [`run`] exits 0 behind an accepted receipt, 1 behind
//! any other receipt, and 2 for a refused record or inputs file.
//!
//! # Nesting
//!
//! [`check_source`], [`check_citation`] and [`check_class`] write values into their sentences by
//! recursion, once for each level of a value's nesting, so each needs every value it reads, of the
//! record, the context and `owner`, within [`json::MAX_DEPTH`](crate::json::MAX_DEPTH) levels.
//! [`lane_verdict`], [`package_verdict`] and [`comparison_read`] write values into their reasons the
//! same way, so callers must keep each input within that depth bound.

mod check;
mod class;
#[cfg(test)]
pub(crate) mod class_support;
mod command;
mod context;
#[cfg(test)]
pub(crate) mod context_support;
mod judge;
mod judges;
mod lane;
#[cfg(test)]
pub(crate) mod lane_support;
mod record;
mod verdict;

pub use check::{
    ASSUMED, EXCLUSIONS, FRAMES, INSUFFICIENT, KEYS, NEVER, PROPERTIES, REOPEN, UNRUN, check,
};
pub use class::{Evidence, RETAINS, judge_class, member_row, quantitative_gaps};
pub use command::run;
pub use context::{RECORD, context};
pub use judge::{ENVELOPE, INPUT_KEYS, Judges, check_inputs, identities, judge};
pub use judges::{Digests, ExistingJudges};
pub use lane::{LANE_TIMEOUT, LaneAdapter, QUINT, lane_pins};
pub use record::{
    CLASS_KEYS, COLUMNS, Context, FAMILIES, ISSUES, JOBS, JUDGES, ROWS, SOURCE_KEYS, STORE,
    SUBJECT, TERMS, Table, VERDICT, check_citation, check_class, check_source, need,
};
pub use verdict::{
    LaneEntry, combine, comparison_read, decided, demoted, lane_verdict, package_verdict,
};

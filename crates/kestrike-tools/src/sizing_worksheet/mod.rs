//! The module sizes shared-volume warm recovery per measured resource as conditional scenarios, each
//! with the probability `not identified`. [`run`] exposes the commands `check` and `evaluate`.
//!
//! Both commands validate the measurement records under `--records` and their revision log against
//! the `qualification` of the manifest `--manifest`, [`hit_gate::MANIFEST`](crate::hit_gate::MANIFEST)
//! by default, through [`measurement_frame::check`](crate::measurement_frame::check). Resolving the
//! frame's and the worksheet's source anchors builds the source lister with Cargo and starts it, and
//! refuses an anchor on a source whose name ends in `.py`, so the commands need the
//! pinned Rust toolchain. `evaluate` reads its inputs file before that validation.
//!
//! # The worksheet
//!
//! The worksheet is `verification/measurement/sizing.json` ([`WORKSHEET`]). It pins the measurement
//! frame and statistics versions it reads ([`PINNED`]), which must be those of the records the
//! command loads, the committed ones by default, maps the parent specification's properties `R14`
//! and `R17` in `properties`, and holds:
//!
//! - `assumptions`: named texts a row or scenario carries into its output. `store-qualification` is
//!   the frame's store column label; `store-outage`, `store-restore` and `store-throttle` keep a
//!   store outage, an operator store restore and a throttled store visible;
//!   `host-loss-keeps-volume` and `actual-volume-loss` separate host loss from volume loss.
//! - `inputs`: each named input, its unit and its kind. A `structural` input is a Rust constant with
//!   its value and a `{path, symbol}` anchor, which must resolve as a production declaration; the
//!   production constant of the anchor's last name in that file, evaluated as a `u128` from its
//!   declaration and the production constants it names in its file and its crate ([`constant`]),
//!   equals the recorded value. An `envelope` input is a key of the
//!   frame's envelope. A `measured` input is a frame field or stage with its unit, the class (one the
//!   frame reports the field for) and stratum of the receipt cell that measures it, optionally the
//!   evidence kinds it admits (the field's by default) and optionally `at`, cell header keys every
//!   admitted kind carries that must equal an envelope, structural or owner input's value. A
//!   `calibrated` input is a frame C2 calibration term with its unit. A `handoff` input names the
//!   owner and the draft of its measured source. An `owner` input is null until its owner records
//!   it, in a unit of [`COUNTS`] a JSON integer from 0 to 2^64 − 1, and at least the value of its
//!   `floor`, a structural input of its unit, when it names one. A handoff or owner input may name
//!   the class it is bound to. `store` marks a store-dependent input and `persisted` a
//!   persisted-layout constant.
//! - `rows`: each resource row: its level ([`LEVELS`]), `host` for the successor host's L_h or
//!   `shared` for L_S (the shared volume, the store, the AZ census and the provider), its resource,
//!   its unit (`s` for a time row, `ratio` for an occupancy row), its value as an arithmetic
//!   expression of at most [`MAX_EXPRESSION`] characters over inputs (names, the literals
//!   [`LITERALS`], `+`, `-`, `*`, `/`, parentheses and `ceil`), its assumptions and its meaning. A
//!   limit or a size enters an expression only as a named input, so the input-kind rules reach it.
//!   A `ratio` row whose occupancy accrues over a duration names that duration under `life`, an
//!   owner input of unit `s` that its expression reads.
//! - `scenarios`: each conditional scenario: its frame class, trigger, the owner's recorded quantile
//!   (null until recorded), assumptions, dependency `steps` of time rows (optionally scaled by a
//!   measured `ratio` input) and `capacity` occupancy rows.
//!
//! # `check`
//!
//! [`check`](fn@check) refuses a worksheet that breaks one of these rules, naming the first it meets:
//!
//! - the pins are those of the records the command loads;
//! - each input's unit is a frame unit, a unit of [`COUNTS`], `extents/object`, `mutations/s` or
//!   `requests/s`;
//! - a scenario's keys are `assumptions`, `capacity`, `class`, `quantile`, `steps` and `trigger`;
//! - each input is read by a scenario and each row is used by one;
//! - each name an expression uses is a declared input;
//! - a measured input's field, unit and class are the frame's, a calibrated input is a C2 term of its
//!   unit, and an envelope input is a key of the frame's envelope;
//! - a step row is in `s`, a step ratio is a measured input of unit `ratio` unmarked `store`, and a
//!   capacity row is a `ratio`;
//! - a row's `life` names an owner input of unit `s` that the row's expression reads, the row is a
//!   `ratio`, and a recorded value of that input is above zero;
//! - only scenarios of the named `class` read a class-bound input, and each row serves either
//!   host-loss scenarios or the volume-loss control;
//! - the `store-qualification` text is the frame's store column label;
//! - a warm scenario carries `host-loss-keeps-volume` and the volume-loss control
//!   `actual-volume-loss`;
//! - a row using a store input carries every store assumption ([`STORE`]);
//! - a `ram` row's expression names inputs unmarked `persisted`, since a persisted-layout input
//!   sizes extent records.
//!
//! It returns the open items: each unrecorded owner input, each handoff input, each unrecorded
//! quantile and each null envelope key the worksheet reads, which the command `check` prints under
//! `open`.
//!
//! # `evaluate`
//!
//! [`evaluate`](fn@evaluate) evaluates the worksheet for an inputs file the campaign analysis
//! writes, which the command `evaluate` reads and hashes. The file has two keys, `receipt` and
//! `values`:
//!
//! - `receipt`: `{path, sha256}` of a comparison receipt, the value of
//!   [`measurement_frame::report`](crate::measurement_frame::report) for a campaign that declared a
//!   contrast. [`receipt_problem`] reads the receipt and admits it where its bytes match the digest,
//!   its format envelope matches the measurement frame's, its `records` match the pins of the
//!   records the caller supplies to `receipt_problem`, its `judge_sha256` and `manifest_sha256`
//!   match the caller's digests (the command passes the measurement frame judge's build-time digest
//!   and the checked manifest's), it holds a `comparison`, it has the shape [`receipt_shape`] tests,
//!   and each of its reasons is one of its withheld control notes. A receipt problem blocks
//!   admission of every measured or calibrated input. [`admit`](fn@admit) checks a measured input's
//!   cell's `degraded` flag and host's `admitted` flag, and a calibrated input's calibration.
//!   `evaluate` accepts the producer's cell verdicts.
//! - `values`: `{input: [{statistic, cell, value, samples, censored, evidence: {path, sha256}}]}`
//!   for measured inputs alone ([`check_values`]): the quantile the value states, the receipt cell
//!   key that measured it, a positive value in the input's unit, the count of observations the
//!   quantile ranks, how many of them were censored (ranked above every completed one) and its raw
//!   evidence. The value and both counts are the campaign analysis's declarations; `evaluate` checks
//!   the evidence digest and the cell identity. `check_values` rejects values for other input kinds,
//!   so an advertised limit, an owner value and the store qualification enter through the worksheet.
//!
//! [`admit`](fn@admit) admits a measured input for a scenario where its samples are enough for the
//! frame to report the scenario's quantile and that quantile ranks among the completed observations,
//! its value names a cell of the receipt's campaign with the input's field, class and stratum, judged
//! as one of the input's evidence kinds, with `degraded` false, on a host whose `admitted` is true,
//! that cell is, for a
//! field the frame hands to sizing, one of the receipt's sizing hand-off, the cell's effective header
//! holds every non-null frame envelope key it carries at the envelope's value and each `at` key at
//! the named input's value, so a value measured at another envelope stays missing, and the value's
//! evidence file matches its digest. The measured input's conditions carry the declared counts, the
//! cell's verdict, the cell's reasons and its evidence column's label where the receipt holds them,
//! and the conditions of its `at` inputs.
//!
//! [`admit`](fn@admit) accepts a calibrated input when the receipt's calibration lists zero reasons,
//! every term has a drift range under [`term_drift`](crate::measurement_frame::term_drift), the
//! statistics record declares a drift band, each term's range ends at or below that band
//! ([`calibration_problem`]), and the input's floor, the lower of value less uncertainty at the start
//! and the end, is positive. The command opens the receipt,
//! the values' evidence and its own files at the supplied paths.
//!
//! Each row evaluates per scenario. A row with a missing input reads `unscored` and names every
//! missing input and why. A row whose expression divides by a value at or below zero reads
//! `unbounded`. `evaluate` refuses a row that evaluates to a
//! negative or non-finite number, and a row whose derivative at the admitted values is positive in a
//! calibrated input or negative in a measured one, since a calibrated floor is conservative for a
//! capacity alone and an upper-quantile measurement for a cost alone; `check` leaves the rows
//! unevaluated. Every other row reads `conditional` with its value, unit, level, the elasticity
//! d ln(value) / d ln(input) of each input whose partial is nonzero at a nonzero value, and its
//! conditions: the owner
//! inputs it rests on, each measured and calibrated input's conditions and its assumptions.
//!
//! The elasticity takes each `ceil`'s partials as its argument's, while the row's value, the
//! operators around a `ceil` and the elasticity's denominator use the rounded values: the `ceil`
//! term responds as to a change that crosses many rounding steps, and stays unchanged inside one
//! step. A step's L_h and L_S are its largest host and shared rows, null without a
//! row of that level, its time the larger of the two times its ratio, and its binding row the
//! largest; the step lists all rows tied for largest as `tied`. A scenario's time is the sum of its
//! step times, its binding path the binding row of each step, and its binding row, with that row's
//! resource and level, the binding row of its longest step, with the binding rows of steps tied for
//! longest as `tied`; an unbounded row binds.
//!
//! A scenario's sensitivity is each input's elasticity of the time: null at a zero time or while a
//! step's binding row ties, and absent while the time is unbounded or withheld. Each scored capacity
//! row holds `fits`, true at a finite ratio up to 1; the largest row is the tightest, with rows tied
//! for it as `tied`, and `unfit` lists each scored or unbounded capacity row above 1; a scenario's
//! time and binding describe its recovery where `unfit` is empty and its capacity holds no
//! `withheld`. A scenario
//! whose step holds an unscored row or a missing ratio holds a null `binding` and `withheld`, those
//! rows and the ratio's reasons, in place of its time and sensitivity, and a capacity with an
//! unscored row holds `withheld`, those rows, in place of `tightest`. Every scenario reads
//! `conditional scenario` with probability `not identified`, states how its time combines quantiles
//! ([`ESTIMATE`]), and lists its assumptions.
//!
//! # The output and the exits
//!
//! The output of `evaluate` holds the envelope ([`ENVELOPE`]), the SHA-256 of the worksheet's and
//! of the inputs file's bytes and `judge_sha256`, each as its caller passes them (the command passes
//! the build-time digest [`judges::digest`](crate::judges::digest)`("sizing_worksheet")` of this
//! module's production files), the record pins, the receipt reference and the receipt's control
//! notes or problem,
//! [`PROVENANCE`], which states whose declarations the receipt's judgments and the values are and
//! which digests `evaluate` compares, the open items and the scenarios. The command writes it to the
//! path of `--output`, and to standard output where `--output` is absent, empty or `--`.
//!
//! [`run`] exits 0 behind help or a command's text, 2 behind a usage fault or a refusal line on
//! standard error, the refusals of the `--output` write included, and 120 where a write to a
//! standard stream fails. Where the process catches SIGXFSZ with
//! [`catch_file_size_signal`](crate::stream::catch_file_size_signal), as the tool's root does ahead
//! of `run`, a write to a standard stream past the soft file size limit returns `EFBIG` and the
//! command exits 120; the `--output` write compares its text with that limit before its first byte
//! and refuses a longer text. The command refuses the read if it cannot reserve the file buffer.
//! If the parser cannot reserve memory for the inputs file, the worksheet or the comparison
//! receipt, the decode of a measured value's cell key cannot reserve memory, or the output writer
//! cannot reserve memory for the output text, the command prints
//! `sizing-worksheet: refused: ` on standard error and exits 2. An allocation that fails in a copy
//! the evaluation makes ends the process: the standard library writes
//! `memory allocation of N bytes failed` on standard error and raises `SIGABRT`, or, for a copy of
//! a [`Text`] or of a sentence built from one, the process aborts with no line, apart from the
//! limbs of a measured input's exceedance count. If that reservation fails, the command reports a
//! refusal and exits 2. The refusal of a file buffer or of those limbs names what found no room.
//! Its sentence and its line are reserved fallibly: where the allocator refuses the sentence as
//! well, the line is `sizing-worksheet: refused: `, and where it refuses the line's room, the
//! command writes the line in pieces. The exit is 2 in each case where the line is written and
//! flushed, and 120 where a write or the flush fails.

use crate::hit_gate::Refusal;
use crate::text::{Text, text};

mod admit;
mod check;
#[cfg(test)]
pub(crate) mod check_support;
mod command;
mod constants;
mod evaluate;
#[cfg(test)]
pub(crate) mod evaluate_support;
mod expression;
mod input;
#[cfg(test)]
mod journal_tests;
mod lines;
mod pins;
mod receipt;
mod spans;

pub use admit::{Admitted, Context, MAX_AT_INPUTS, admit};
pub use check::{LEVELS, PINNED, STORE, WORKSHEET, check, load};
pub use command::run;
pub use constants::{Constants, constant, declared};
pub use evaluate::{ENVELOPE, ESTIMATE, Judges, PROVENANCE, evaluate};
pub use expression::{Derived, Expression, LITERALS, MAX_EXPRESSION, names};
pub use input::{COUNTS, check_input};
pub use lines::{Lines, input_lines};
pub use receipt::{calibration_problem, check_values, receipt_problem, receipt_shape};

#[must_use = "the worksheet is refused only where the caller returns the refusal"]
pub(crate) fn malformed(message: &Text) -> Refusal {
    Refusal::refused(text!("malformed sizing worksheet: ", message))
}

#[must_use = "the inputs file is refused only where the caller returns the refusal"]
pub(crate) fn malformed_inputs(message: &Text) -> Refusal {
    Refusal::refused(text!("malformed inputs file: ", message))
}

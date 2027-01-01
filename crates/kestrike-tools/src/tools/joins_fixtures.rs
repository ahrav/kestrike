//! The `joins_fixtures` command writes the directed traces of one replayed projection of the joins: those of capture with
//! suffix, for the replay against one storage, or, by its first argument, those of coverage with preservation
//! (`--coverage-preserve`), for the replay against the takeover histories' world, or those of a pass to the settlement of
//! its Publish (`--pass-publication`), for the replay against one storage and its checkpoint slots.
//!
//! Each trace follows the recipe of one witness of the projection, under a case text that holds the projection's module
//! of `joins.qnt` with its bound set to the recipe's length. It records under `#meta.joins` its recipe, its seed, its
//! number of steps and the SHA-256 of the whole of `joins.qnt` and of each source model, which lie unchanged beside the
//! case text.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use crate::fixtures::{Model, OutputPolicy, PoolStyle, Pooled, Style, write_pooled};
use crate::json::{self, Object, Value};
use crate::quint_check::join;

pub const NAME: &str = "joins_fixtures";

const MODEL: Model = Model {
    tool: NAME,
    about: "Joint traces of a projection of the joins: capture with suffix, or, by the first argument, coverage with preservation (`--coverage-preserve`) or a pass to its Publish's settlement (`--pass-publication`).",
    name: join::MODEL,
    style: Style::Format,
    limit: Some(Duration::from_secs(60)),
};

/// Refuses a run of which a state's member `turn` records another turn than the state's index. Quint compares a witness
/// with the turn, so it passes a run that leaves the turn as it was at a step.
pub(super) fn numbered(run: &Object, turn: &str) -> Result<(), String> {
    let Some(Value::Array(states)) = run.get("states") else {
        return Err("the run holds no states".into());
    };
    for (i, state) in states.iter().enumerate() {
        let own = Some(format!("{{\"#bigint\":\"{i}\"}}"));
        if !matches!(state, Value::Object(state) if state.get(turn).map(json::text) == own) {
            return Err(format!("state {i} records another turn"));
        }
    }
    Ok(())
}

pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let (replay, args) = match args.split_first() {
        Some((mode, rest)) if mode == "--coverage-preserve" => (&join::COVERAGE_PRESERVE, rest),
        Some((mode, rest)) if mode == "--pass-publication" => (&join::PASS_PUBLICATION, rest),
        _ => (&join::CAPTURE_SUFFIX, args),
    };
    write_pooled(
        &Pooled {
            model: &MODEL,
            output: OutputPolicy::Empty,
            style: PoolStyle::Standard,
            sources: replay.sources,
            invariant: Some(join::Replay::reached),
        },
        top,
        args,
        |joins| replay.writer_traces(joins),
        |run, _| numbered(run, "turn"),
    )
}

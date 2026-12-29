//! Simulation names the model's witnesses on the command line. TLC selects the case's invariant or
//! temporal property and uses the evidence directory's configuration.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use super::{Case, Command, Refusal, forms, session_cases::witness_model};
use crate::paths;

const SEED: &str = "0x51";
pub(crate) const SAMPLES: &str = "400";
pub(super) const STEPS: &str = "40";
const REPLAY_TEST: &str = "net::q1_replay_tests::connect_replays_generated_q1_traces";

pub(super) fn command(
    case: &Case,
    quint: &OsStr,
    directory: &Path,
    port: Option<u16>,
    model: Option<&str>,
) -> Result<Vec<OsString>, Refusal> {
    let f = case.fields();
    Ok(match f.command {
        Command::Typecheck => forms::typecheck_argv(quint, super::session::MODEL),
        Command::Replay => {
            super::session::unaltered_replay(case)?;
            forms::replay_argv(REPLAY_TEST)
        }
        Command::Simulate => {
            let invariant = f
                .invariant
                .as_deref()
                .ok_or_else(|| Refusal(format!("{}: simulate needs an invariant", f.name)))?;
            let mut argv = vec![quint.into()];
            argv.extend(
                [
                    "run",
                    "case.qnt",
                    "--main",
                    "q1case",
                    "--backend",
                    "typescript",
                    "--seed",
                    SEED,
                    "--max-samples",
                    SAMPLES,
                    "--max-steps",
                    STEPS,
                    "--invariant",
                    invariant,
                    "--witnesses",
                ]
                .map(OsString::from),
            );
            argv.extend(forms::witnesses(witness_model(model)?).map(OsString::from));
            argv
        }
        Command::Tlc => {
            let (kind, prop) = if let Some(inv) = f.invariant.as_deref().filter(|s| !s.is_empty()) {
                ("--invariant", inv)
            } else {
                (
                    "--temporal",
                    f.temporal
                        .as_deref()
                        .expect("a TLC case has one named property"),
                )
            };
            let endpoint = format!(
                "127.0.0.1:{}",
                port.map_or_else(|| "None".into(), |p| p.to_string())
            );
            vec![
                quint.into(),
                "verify".into(),
                "case.qnt".into(),
                "--main".into(),
                "q1case".into(),
                "--backend".into(),
                "tlc".into(),
                "--server-endpoint".into(),
                endpoint.into(),
                "--tlc-config".into(),
                OsString::from_vec(paths::pure_bytes(&paths::join(
                    directory.as_os_str().as_bytes(),
                    b"tlc.json",
                ))),
                kind.into(),
                prop.into(),
            ]
        }
    })
}

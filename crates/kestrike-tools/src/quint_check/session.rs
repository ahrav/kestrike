//! The session family uses `session.qnt` and eight model constants. Each case runs on an instance module
//! `q1case` that imports the model's copy, or on `replay.qnt` for the Connect replay.

use std::ffi::OsString;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::dispatch::Call;
use super::{Case, Command, Error, Expected, Fields, Pairs, forms, read_text, refused};
use crate::fixtures::case::module;
use crate::python::WORD;
use crate::text::Text;

pub const CONSTANTS: [(&str, &str); 8] = [
    ("CLIENTS", "Set(\"c1\", \"c2\")"),
    ("BOOTS", "2"),
    ("REKEYS", "1"),
    ("FAULTS", "2"),
    ("CAP_TO_OWNER", "2"),
    ("CAP_TO_CLIENT", "1"),
    ("COPIES", "2"),
    ("REPEATS", "2"),
];
pub const SEED: &str = "0x51";
pub const SAMPLES: &str = "400";
pub const STEPS: &str = "40";
pub const REPLAY_TEST: &str = "net::q1_replay_tests::connect_replays_generated_q1_traces";
pub const SAFETY_SECONDS: u64 = 5400;

const MUTANTS: [(&str, &str, &str, &str); 7] = [
    (
        "mutant-reuse-epoch",
        "distinctEpochs",
        "val epoch = raised.issued + 1",
        "val epoch = raised.issued",
    ),
    (
        "mutant-data-ignores-epoch",
        "dataNamesActive",
        "val admitted = names(c.active, f)",
        "val admitted = handshake(c.active).client == f.client and isSome(c.active)",
    ),
    (
        "mutant-hello-drops-active",
        "agreement",
        "pending: Some(h) }",
        "pending: Some(h), active: None }",
    ),
    (
        "mutant-reopen-untracked",
        "agreement",
        "sendHello(s, peer, { ...c, opening: true })",
        "sendHello(s, peer, c)",
    ),
    (
        "mutant-mismatch-drops-pending",
        "staleChangesNothing",
        "if (f.client != c.nonce) (st, { ...ev, verdict: \"mismatch\" })",
        "if (f.client != c.nonce) ({ ...st, clients: st.clients.set(f.peer, { ...c, pending: None }) }, \
         { ...ev, verdict: \"mismatch\" })",
    ),
    (
        "mutant-confirm-shifts-epoch",
        "activationBinds",
        "val h = { epoch: f.epoch, client: f.client }",
        "val h = { epoch: f.epoch + 1, client: f.client }",
    ),
    (
        "mutant-ready-skips-pending",
        "activationBinds",
        "      else if (not(names(c.pending, f))) (st, { ...ev, verdict: \"mismatch\" })\n      \
         else if (f.seq != c.sent) (st, { ...ev, verdict: \"stale\" })\n",
        "      else if (not(isSome(c.pending))) (st, { ...ev, verdict: \"mismatch\" })\n",
    ),
];
fn pairs(items: &[(&str, &str)]) -> Pairs {
    items
        .iter()
        .map(|&(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
}

/// # Errors
///
/// `cases` returns the first error from [`Case::new`] in case order.
pub fn cases(witnesses: &[String]) -> Result<Vec<Case>, Error> {
    let tlc = |name: &str, invariant: &str| Fields {
        invariant: Some(invariant.to_owned()),
        ..Fields::named(name)
    };
    let mut fields = vec![
        Fields {
            command: Command::Typecheck,
            ..Fields::named("typecheck")
        },
        Fields {
            command: Command::Replay,
            ..Fields::named("connect-replay")
        },
        Fields {
            command: Command::Simulate,
            ..tlc("simulation", "safety")
        },
    ];
    for witness in witnesses {
        fields.push(Fields {
            extra: format!("  val unreached = not({witness})\n"),
            expected: Expected::Violation,
            ..tlc(&format!("reach-{witness}"), "unreached")
        });
    }
    fields.push(Fields {
        settings: pairs(&[("FAULTS", "3")]),
        deadline: Some(SAFETY_SECONDS),
        ..tlc("safety", "safety")
    });
    fields.push(Fields {
        temporal: Some("progress".to_owned()),
        ..Fields::named("progress")
    });
    fields.push(Fields {
        settings: pairs(&[("REPEATS", "-1")]),
        temporal: Some("progress".to_owned()),
        expected: Expected::Violation,
        lasso: true,
        ..Fields::named("broken-progress")
    });
    for &(name, invariant, old, new) in &MUTANTS {
        fields.push(Fields {
            settings: if name == "mutant-ready-skips-pending" {
                pairs(&[("FAULTS", "3")])
            } else {
                Pairs::new()
            },
            expected: Expected::Violation,
            mutations: pairs(&[(old, new)]),
            ..tlc(name, invariant)
        });
    }
    fields.push(Fields {
        extra: "  val unreached = not(witnessReboot)\n".to_owned(),
        mutations: pairs(&[(
            "          reboot(peer), reopen(peer) },",
            "          reopen(peer) },",
        )]),
        ..tlc("mutant-step-drops-reboot", "unreached")
    });
    fields.into_iter().map(Case::new).collect()
}

pub fn instance(case: &Case) -> String {
    let bindings = forms::bindings(&CONSTANTS, &case.settings);
    module("q1case", "session", &bindings, &case.extra)
}

/// # Errors
///
/// `model` returns [`Error::Read`] for `session.qnt` and the refusal of [`apply_mutations`].
pub fn model(case: &Case, source: &Path) -> Result<String, Error> {
    apply_mutations(case, read_text(&source.join("session.qnt"))?)
}

/// # Errors
///
/// `apply_mutations` returns [`Error::Refused`] naming the count of a target that occurs other than once.
pub fn apply_mutations(case: &Case, mut text: String) -> Result<String, Error> {
    for (old, new) in &case.mutations {
        let count = text.matches(old.as_str()).count();
        if count != 1 {
            return Err(refused(format!(
                "{}: mutation target count is {count}, expected 1",
                case.name
            )));
        }
        text = text.replace(old.as_str(), new);
    }
    Ok(text)
}
static IMPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)import session\((.*?)\) as Q").expect("the pattern compiles")
});
static BINDING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r"({w}+) = (Set\([^)]*\)|-?{w}+)", w = *WORD))
        .expect("the pattern compiles")
});

/// # Errors
///
/// `replay_instance` returns [`Error::Read`] for `replay.qnt` and the refusal of [`bind_replay`].
pub fn replay_instance(source: &Path) -> Result<String, Error> {
    let text = read_text(&source.join("replay.qnt"))?;
    bind_replay(&text)?;
    Ok(text)
}

/// `bind_replay` reads the bindings of the first `import session(...) as Q` of `text`; a name bound twice
/// takes its last value.
///
/// # Errors
///
/// `bind_replay` returns [`Error::Refused`] when the bindings differ from [`CONSTANTS`] in a name or a value.
pub fn bind_replay<'a>(text: &'a str) -> Result<(), Error> {
    let mut bindings: Vec<(&'a str, &'a str)> = Vec::new();
    if let Some(found) = IMPORT.captures(text) {
        let imported = found.get(1).map_or("", |group| group.as_str());
        for binding in BINDING.captures_iter(imported) {
            let (Some(name), Some(value)) = (binding.get(1), binding.get(2)) else {
                continue;
            };
            match bindings
                .iter_mut()
                .find(|(known, _)| *known == name.as_str())
            {
                Some((_, held)) => *held = value.as_str(),
                None => bindings.push((name.as_str(), value.as_str())),
            }
        }
    }
    let value = |pairs: &[(&'a str, &'a str)], name: &str| -> Option<&'a str> {
        pairs
            .iter()
            .find(|(known, _)| *known == name)
            .map(|&(_, value)| value)
    };
    let mut differ: Vec<&str> = bindings
        .iter()
        .chain(CONSTANTS.iter())
        .map(|&(name, _)| name)
        .filter(|&name| value(&bindings, name) != value(&CONSTANTS, name))
        .collect();
    if differ.is_empty() {
        return Ok(());
    }
    differ.sort_unstable();
    differ.dedup();
    let constants: Vec<String> = CONSTANTS
        .iter()
        .map(|&(name, value)| format!("{}: {}", Text::from(name).repr(), Text::from(value).repr()))
        .collect();
    Err(refused(format!(
        "replay.qnt binds {} other than the runner's constants {{{}}}",
        super::repr_list(differ),
        constants.join(", ")
    )))
}
/// `inputs` gives `session.qnt`, the model's copy with the case's mutations, and beside it `replay.qnt` for
/// the replay or the instance `case.qnt` for every other command.
///
/// # Errors
///
/// `inputs` returns [`Error::Refused`] if a mutation target occurs other than once or, for
/// `Command::Replay`, if the replay bindings differ from [`CONSTANTS`].
pub fn inputs(case: &Case, source: &Path) -> Result<Pairs, Error> {
    let model = model(case, source)?;
    let (name, text) = if case.command == Command::Replay {
        ("replay.qnt", replay_instance(source)?)
    } else {
        ("case.qnt", instance(case))
    };
    Ok(vec![
        ("session.qnt".to_owned(), model),
        (name.to_owned(), text),
    ])
}

/// # Errors
///
/// `command` returns [`Error::Refused`] for a simulation without an invariant and for a `tlc` case when
/// `call` supplies no port for `--server-endpoint`.
pub fn command(case: &Case, call: &Call<'_>) -> Result<Vec<OsString>, Error> {
    let words = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
    let mut argv = vec![call.quint.to_owned()];
    match case.command {
        Command::Typecheck => return Ok(forms::typecheck(call.quint, "session.qnt")),
        Command::Replay => return Ok(forms::replay(REPLAY_TEST)),
        Command::Simulate => {
            let Some(invariant) = case.fields().invariant.as_deref() else {
                return Err(refused(format!(
                    "{}: a simulate case names no invariant for its argv",
                    case.name
                )));
            };
            argv.extend(forms::split(&format!(
                "run case.qnt --main q1case --backend typescript --seed {SEED} --max-samples {SAMPLES} \
                 --max-steps {STEPS} --invariant"
            )));
            argv.extend([OsString::from(invariant), OsString::from("--witnesses")]);
            argv.extend(call.witnesses.iter().map(OsString::from));
        }
        Command::Tlc => {
            let endpoint = forms::endpoint(case, call)?;
            argv.extend(forms::split(
                "verify case.qnt --main q1case --backend tlc --server-endpoint",
            ));
            argv.push(endpoint);
            argv.push(OsString::from("--tlc-config"));
            argv.push(forms::tlc_config(call.directory));
            argv.extend(match case.invariant() {
                Some(invariant) => words(&["--invariant", invariant]),
                None => words(&["--temporal", case.temporal().unwrap_or("")]),
            });
        }
    }
    Ok(argv)
}

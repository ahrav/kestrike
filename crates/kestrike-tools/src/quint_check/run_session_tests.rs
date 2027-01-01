//! The session replay reads one pair of model files, the runner's staged copy, and the digests of the case's record and
//! the roster of its verdict are of that pair.
//!
//! Each case runs `connect-replay` on a scratch copy of the two model files. A stand-in takes Cargo's place and names
//! its spec as the replay's test does; another takes the place of the selected Quint.

use std::fs;
use std::path::{Path, PathBuf};

use super::super::*;
use crate::fixtures::tests::script;
use crate::measurement_frame::test_support::{printed, shell_word};
use crate::paths::tests::Scratch;
use crate::python::hexdigest;
use crate::quint_check::case_tests::{object, text};
use crate::quint_check::{DISPATCH, sweep_tests::source_text};

const PAIR: [&str; 2] = ["session.qnt", "replay.qnt"];
const BATCHES: [&str; 2] = ["step", "openThenReopen"];

/// `init` and the choices of the checkout model's `step`, written out.
const ACTIONS: [&str; 12] = [
    "init",
    "retry",
    "deliverToOwner",
    "deliverToClient",
    "clientData",
    "ownerData",
    "reboot",
    "reopen",
    "lose",
    "duplicate",
    "rekey",
    "stabilize",
];

/// The commands that print a passing replay whose traces ran each of `actions`.
fn passes(actions: &[&str]) -> String {
    let counts: Vec<String> = actions.iter().map(|name| format!("{name}:5")).collect();
    let report = format!(
        "q1 connect replay: traces=60 actions=600 longest=12 per_action={} agreement=all",
        counts.join(",")
    );
    printed(&report) + "\n" + &printed("test result: ok. 1 passed; 0 failed") + "\n"
}

/// A scratch directory that holds the models at `quint`, the stand-ins at `bin`, what the stand-in for Quint kept at
/// `kept`, another pair at `other` and the cases' directories at `output`.
struct World(Scratch);

impl World {
    /// The models are the checkout's, with line feeds alone.
    fn new() -> Self {
        let world = Self(Scratch::new("quint-staged-pair"));
        for directory in ["quint", "bin", "kept", "other", "output"] {
            fs::create_dir(world.at(directory)).unwrap();
        }
        let checkout = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../quint");
        for file in PAIR {
            let model = newlines(source_text(&checkout, file));
            fs::write(world.at("quint").join(file), model).unwrap();
            fs::write(world.at("other").join(file), "module other {}\n").unwrap();
        }
        world
    }

    fn at(&self, below: &str) -> PathBuf {
        self.0.0.join(below)
    }

    fn digest(&self, below: &str) -> String {
        hexdigest(&fs::read(self.at(below)).unwrap())
    }

    /// Loads the scratch models, runs `behind_the_load` and then the case, whose environment names the pair at `other`.
    /// `cargo` is the body of the stand-in for Cargo.
    fn replayed(&self, cargo: &str, behind_the_load: impl FnOnce()) -> End {
        let models = self.at("quint");
        let loaded = DISPATCH.load_chosen(&models, &["connect-replay"]).unwrap();
        let named = |case: &&Case| case.fields().name == "connect-replay";
        let case = loaded.cases().iter().find(named).unwrap();
        behind_the_load();
        script(
            &self.at("bin/cargo"),
            &format!("#!/bin/sh\nset -eu\n{cargo}"),
        );
        let quint = format!(
            "#!/bin/sh\nset -eu\n\
             case \" $* \" in *' --step openThenReopen '*) batch=openThenReopen ;; *) batch=step ;; esac\n\
             kept={}/$batch\nmkdir \"$kept\"\nprintf '%s' \"$2\" > \"$kept/spec\"\n\
             cp \"$2\" \"$kept/replay.qnt\"\ncp \"${{2%/*}}/session.qnt\" \"$kept/session.qnt\"\n",
            shell_word(self.at("kept"))
        );
        script(&self.at("bin/selected-quint"), &quint);
        let mut environ: Environ = std::env::vars_os().collect();
        let mut path = self.at("bin").into_os_string();
        path.push(":/usr/bin:/bin");
        environ::set(&mut environ, "PATH", path);
        let inherited = self.at("other/replay.qnt").into();
        environ::set(&mut environ, "KESTRIKE_Q1_REPLAY_SPEC", inherited);
        let (interrupt, mut out) = (Interrupt::new(), Vec::new());
        Runner::new(&environ, &interrupt, &mut out).run_case(
            &loaded,
            case,
            &models,
            &self.at("output"),
            self.at("bin/selected-quint").as_os_str(),
            &Integer::from(1u64),
        )
    }
}

fn recorded(end: &End, file: &str) -> String {
    let End::Passed(result) = end else {
        panic!("{end:?}")
    };
    let inputs = object(object(result).get("inputs").unwrap());
    text(inputs.get(file).unwrap()).to_owned()
}

/// Both batches read the bytes whose digests the record holds, though the models change behind the staging and the
/// environment names another pair. Each batch's spec is the staged file's absolute path, since the test's process starts
/// in another directory than the stand-in's. The model's one CRLF line reaches Quint and the digest as LF. A runner that
/// leaves the inherited value in place fails here, and so does one that removes it and sets none.
#[test]
fn each_batch_of_the_session_replay_reads_the_staged_pair_that_its_record_digests() {
    let world = World::new();
    let session = world.at("quint/session.qnt");
    let model = fs::read_to_string(&session).unwrap();
    fs::write(&session, model.replacen('\n', "\r\n", 1)).unwrap();
    let models = shell_word(world.at("quint"));
    let cargo = format!(
        "for file in session.qnt replay.qnt; do echo '// changed' >> {models}/$file; done\n\
         spec=${{KESTRIKE_Q1_REPLAY_SPEC-{models}/replay.qnt}}\n\
         quint run \"$spec\" --main replay\n\
         quint run \"$spec\" --main replay --step openThenReopen\n{}",
        passes(&ACTIONS)
    );
    let end = world.replayed(&cargo, || ());
    for file in PAIR {
        let digest = recorded(&end, file);
        for batch in BATCHES {
            let read = world.digest(&format!("kept/{batch}/{file}"));
            assert_eq!(read, digest, "{file} of the batch {batch}");
        }
        assert_ne!(world.digest(&format!("quint/{file}")), digest, "{file}");
    }
    assert_eq!(recorded(&end, "session.qnt"), hexdigest(model.as_bytes()));
    let staged = world.at("output/connect-replay/replay.qnt");
    for batch in BATCHES {
        let spec = fs::read_to_string(world.at(&format!("kept/{batch}/spec"))).unwrap();
        assert_eq!(
            spec,
            staged.to_str().unwrap(),
            "the spec of the batch {batch}"
        );
    }
}

/// The verdict holds the log to the actions of the staged text. The model gains an action between the load and the
/// case's start, and the stand-in for Cargo puts the loaded text back: a log that counts the action passes, and one that
/// counts the loaded text's actions alone does not. A roster of the loaded text, or of the models' directory behind the
/// child, turns both ends round.
#[test]
fn the_session_replay_s_verdict_takes_its_roster_from_the_staged_model() {
    let grown = [&ACTIONS[..], &["planted"]].concat();
    for (counted, holds) in [(&grown[..], true), (&ACTIONS[..], false)] {
        let world = World::new();
        let session = world.at("quint/session.qnt");
        let model = fs::read_to_string(&session).unwrap();
        let opens = "  action step = any {\n";
        assert_eq!(model.matches(opens).count(), 1);
        let staged = model.replacen(opens, &format!("{opens}    planted,\n"), 1);
        let loaded = world.at("loaded.qnt");
        fs::write(&loaded, &model).unwrap();
        let restores = format!("cp {} {}\n", shell_word(&loaded), shell_word(&session));
        let end = world.replayed(&(restores + &passes(counted)), || {
            fs::write(&session, &staged).unwrap()
        });
        if holds {
            assert_eq!(recorded(&end, "session.qnt"), hexdigest(staged.as_bytes()));
        } else {
            let refused = "connect-replay: the replay ran 60 traces of 600 actions reaching {";
            assert!(
                matches!(&end, End::Failed(reason) if reason.starts_with(refused)),
                "{end:?}"
            );
        }
    }
}

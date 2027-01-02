//! Stand-in judges for the receipt's cases. [`StandIn`] answers each call from a map of results by
//! the key the call names: the evidence path of a lane, the `episode` file of a fault-injection
//! profile, the evidence directory of a rerun ([`NONE_KEY`] where it is null) and the path of every
//! other call. A result is `{value}`, `{refusal}` or `{fault, sentence}`, with `read` naming the
//! digests the call records in `seen` before it answers, or `{mirror: true}` for a rerun that
//! reproduces the run record the result of `gd-GD-2` holds.

use super::{Faulted, Judges, ended, graded, rerun};
use crate::gameday::test_support::tree;
use crate::gameday::{Command, command};
use crate::hit_gate::Refusal;
use crate::host_stop::Disk;
use crate::json::{self, Object, Value};
use crate::measurement_frame::test_support::members;
use crate::paths::tests::Scratch;
use crate::text::Text;

/// The key of a rerun whose evidence directory is null.
pub(crate) const NONE_KEY: &str = "\u{0}none";

/// The seal a rerun of the mirror form names.
pub(crate) const SEAL_PIN: &str =
    "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd";

const STATED: &str = "gd-GD-2";

/// `StandIn` logs each call as its method's name and arguments in `calls`. With `forgets` false,
/// [`Judges::forget`] leaves `seen` as it stands, so `seen` holds the reads of every earlier call.
pub(crate) struct StandIn {
    results: Object,
    seen: Object,
    calls: Vec<Value>,
    forgets: bool,
    reruns: Option<Rerunning>,
}

impl StandIn {
    pub(crate) fn new(results: Object) -> Self {
        Self {
            results,
            seen: Object::new(),
            calls: Vec::new(),
            forgets: true,
            reruns: None,
        }
    }

    pub(crate) fn rerunning(results: Object, reruns: Rerunning) -> Self {
        Self {
            reruns: Some(reruns),
            ..Self::new(results)
        }
    }

    pub(crate) fn unforgetting(results: Object) -> Self {
        Self {
            forgets: false,
            ..Self::new(results)
        }
    }

    pub(crate) fn calls(&self) -> &[Value] {
        &self.calls
    }

    /// `primed` replaces the recorded path-to-digest map with `seen`.
    pub(crate) fn primed(mut self, seen: Object) -> Self {
        self.seen = seen;
        self
    }

    fn logged(&mut self, method: &str, arguments: Vec<Value>) {
        let mut call = vec![Value::String(Text::from(method))];
        call.extend(arguments);
        self.calls.push(Value::Array(call));
    }

    fn answer(&mut self, key: &Text) -> Result<Value, Refusal> {
        let Some(found) = self.results.get_text(key).cloned() else {
            return Err(Refusal::fault(Text::from(key.repr())));
        };
        let found = members(&found);
        if let Some(read) = found.get("read") {
            for (path, digest) in members(read).iter() {
                self.seen.insert(path.clone(), digest.clone());
            }
        }
        if let Some(value) = found.get("value") {
            return Ok(value.clone());
        }
        if let Some(Value::String(sentence)) = found.get("refusal") {
            return Err(Refusal::refused(sentence.clone()));
        }
        if let (Some(_), Some(Value::String(sentence))) =
            (found.get("fault"), found.get("sentence"))
        {
            return Err(Refusal::fault(sentence.clone()));
        }
        assert_eq!(
            found.get("mirror"),
            Some(&Value::Bool(true)),
            "a result of {key:?}"
        );
        self.mirrored()
    }

    fn mirrored(&self) -> Result<Value, Refusal> {
        let stated = self.results.get(STATED).map(members);
        let Some(stated) = stated.and_then(|stated| stated.get("value")) else {
            panic!("a rerun of the mirror form needs the value of {STATED}");
        };
        let Value::Object(stated) = stated else {
            return Ok(stated.clone());
        };
        let Some(record) = stated.get("record") else {
            return Ok(Value::Object(stated.clone()));
        };
        let mut identity = Object::new();
        identity.insert("seal_sha256", Value::String(Text::from(SEAL_PIN)));
        let mut reran = Object::new();
        reran.insert("record", record.clone());
        reran.insert("identity", Value::Object(identity));
        Ok(Value::Object(reran))
    }
}

fn word(text: &Text) -> Value {
    Value::String(text.clone())
}

impl Judges for StandIn {
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        let module = module.map_or(Value::Null, word);
        self.logged(
            "lane",
            vec![word(job), module, word(evidence), word(revision)],
        );
        self.answer(evidence)
    }

    fn acceptance(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.logged("acceptance", vec![word(path)]);
        self.answer(path)
    }

    fn hit_gate(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.logged("hit_gate", vec![word(path)]);
        self.answer(path)
    }

    fn fis(&mut self, profile: &Text, files: &Value, revision: &Text) -> Result<Value, Refusal> {
        self.logged("fis", vec![word(profile), files.clone(), word(revision)]);
        let Some(Value::String(episode)) = members(files).get("episode") else {
            panic!("the profile {profile:?} names an episode file");
        };
        let episode = episode.clone();
        self.answer(&episode)
    }

    fn gameday(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.logged("gameday", vec![word(path)]);
        self.answer(path)
    }

    fn rerun(&mut self, evidence: Option<&Text>) -> Result<Value, Faulted> {
        self.logged("rerun", vec![evidence.map_or(Value::Null, word)]);
        if let Some(reruns) = &self.reruns {
            return reruns.ran(evidence);
        }
        let key = evidence.cloned().unwrap_or_else(|| Text::from(NONE_KEY));
        Ok(self.answer(&key)?)
    }

    fn rehearsal(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.logged("rehearsal", vec![word(path)]);
        self.answer(path)
    }

    fn forget(&mut self) {
        if self.forgets {
            self.seen = Object::new();
        }
    }

    fn seen(&self) -> &Object {
        &self.seen
    }
}

pub(crate) fn neither(_: &Value, _: &Value) -> Result<(Option<Object>, Option<Text>), Refusal> {
    Ok((None, None))
}

pub(crate) fn doubting(_: &Value, _: &Value) -> Result<(Option<Object>, Option<Text>), Refusal> {
    Ok((
        None,
        Some(Text::from("the stand-in judge read no evidence")),
    ))
}

pub(crate) fn refusing(_: &Value, _: &Value) -> Result<(Option<Object>, Option<Text>), Refusal> {
    let reason = Text::from("the stand-in judge refuses the record");
    Ok((Some(graded("MISSING", reason, Value::Null)), None))
}

/// `Rerunning` supplies this digest to [`ended`] as `sha256 {IMAGE}` and a line feed.
pub(crate) const IMAGE: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";

/// `Rerunning::ran` returns [`rerun`]'s own sentence where the evidence is none or names no path.
/// For a path that exists, it returns what [`ended`] reads of the `failing` exit and standard
/// error where `failing` is set, and else of the game-day judge's command, run in the test's
/// process over `catalog` and `profiles` written under `scratch`. Where `crowded` is set beside
/// `failing`, the rerun leaves a record of [`CROWDED`] bytes, and [`ended`] runs under a limit that
/// grants the image's digest and refuses the room for the record's bytes and for the sentence
/// of that fault.
pub(crate) struct Rerunning {
    pub(crate) catalog: Value,
    pub(crate) profiles: Value,
    /// The parent of each rerun's own directory, apart from the evidence directory.
    pub(crate) scratch: std::path::PathBuf,
    /// The exit code and the standard error that [`Rerunning::ran`] hands [`ended`] for a path
    /// that exists.
    pub(crate) failing: Option<(i32, &'static str)>,
    /// Whether the record's read of a `failing` rerun finds no room.
    pub(crate) crowded: bool,
}

/// The bytes of the record that a crowded rerun leaves.
const CROWDED: usize = 1 << 15;

impl Rerunning {
    /// The rerun's result, where the rerun is no fault.
    pub(crate) fn reran(&self, evidence: Option<&Text>) -> Value {
        self.ran(evidence).expect("the rerun is no fault")
    }

    fn ran(&self, evidence: Option<&Text>) -> Result<Value, Faulted> {
        let directory = evidence.and_then(Text::to_os).map(std::path::PathBuf::from);
        let Some(directory) = directory.filter(|path| std::fs::symlink_metadata(path).is_ok())
        else {
            let environ = Vec::new();
            return rerun(
                &[],
                &self.scratch,
                evidence,
                &self.catalog,
                &self.profiles,
                &environ,
            );
        };
        let evidence = evidence.expect("a directory stands for evidence");
        let scratch = Scratch::under(&self.scratch, "rerun");
        let record = scratch.0.join("record.json");
        let printed = format!("sha256 {IMAGE}\n");
        if let Some((code, said)) = self.failing {
            let read = || {
                ended(
                    Some(code),
                    printed.as_bytes(),
                    said.as_bytes(),
                    &record,
                    evidence,
                )
            };
            if !self.crowded {
                return read();
            }
            crate::hit_gate::test_support::file(&record, &vec![b' '; CROWDED]);
            // The limit grants the digest's 64 bytes and a copy of the record's path, and it
            // refuses the record's bytes and the fault's sentence, which is longer than the
            // path by more than eight bytes.
            let limit = (record.as_os_str().len() + 8).max(IMAGE.len());
            assert!(limit < CROWDED, "the record's path takes {limit} bytes");
            return crate::heap::limited(limit, read);
        }
        let catalog = scratch.0.join("catalog.json");
        let profiles = scratch.0.join("profiles.json");
        for (path, value) in [(&catalog, &self.catalog), (&profiles, &self.profiles)] {
            std::fs::write(path, json::line(value)).expect("a scratch file is written");
        }
        let request = Command {
            evidence: directory.as_os_str(),
            record: record.as_os_str(),
            catalog: &catalog,
            profiles: &profiles,
            identity: false,
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = command(&tree(), &request, &Disk, &mut out, &mut err);
        ended(
            Some(i32::from(code)),
            printed.as_bytes(),
            &err,
            &record,
            evidence,
        )
    }
}

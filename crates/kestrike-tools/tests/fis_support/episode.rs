//! [`Scene`], one episode's run over the plane: a scratch directory with the mappings file, the
//! observer, artifacts and custody directories, the checked-in profiles with the changes a case
//! makes, the base contract, and the plane whose replies and held case the case scripts. A case
//! scripts every reply of the run in order, holds the case its start hands out, and posts the lane's
//! readiness to the observer log at a time on the plane's clock, as the lane appends it beside the
//! run. [`Scene::run`] builds the episode, runs it and returns what it recorded as [`Ran`].
//!
//! The scene's `PATH` holds one directory of the scratch directory, whose `git` is a link to
//! [`ECHO`]: the revision of every scene is the words the run gives `git`, which [`Scene::revision`]
//! names, and no scene starts the host's `git` or reads the checkout's history.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use kestrike_tools::environ::Environ;
use kestrike_tools::fis_controller::{
    Episode, Invocation, Stopped, check_manifest, check_operator, phase_bound,
};
use kestrike_tools::hardware_host::Reservation;
use kestrike_tools::host_stop::{Delivered, Disk, Files, Record};
use kestrike_tools::json::{self, Text, Value};

use super::calls::{ANY, Reply};
use super::case::{Case, Handle};
use super::clock::{Clock, Post};
use super::plane::Plane;
use super::starts::Started;
use super::{Folder, VOLUME, hardware_manifest, member, operator, profiles, tree, value};

/// The plane's clock at the run's start, in seconds.
pub(crate) const T0: f64 = 1000.0;

/// The command the scene's lane is started by: a quoted word that holds a space and an empty quoted
/// word, which the shell's rules and a split at spaces read differently.
pub(crate) const LANE: &str = "/usr/bin/env 'lane stand-in' ''";

/// The program the scene's `git` links to: it prints its words on one line.
pub(crate) const ECHO: &str = "/usr/bin/echo";

pub(crate) const PROFILES_SHA256: &str =
    "1f1e1d1c1b1a19181716151413121110f0e0d0c0b0a090807060504030201000";

/// The episode of every scene.
pub(crate) const EPISODE: &str = "e1";

/// A described volume of the base contract: gp3, tagged disposable, attached to `i-1` alone, with
/// `changes` set over it.
pub(crate) fn volume(changes: &[(&str, &str)]) -> Value {
    let mut described = value(&format!(
        r#"{{"VolumeId": "{VOLUME}", "VolumeType": "gp3",
            "Tags": [{{"Key": "disposable", "Value": "true"}}],
            "Attachments": [{{"InstanceId": "i-1", "State": "attached"}}]}}"#
    ));
    let Value::Object(fields) = &mut described else {
        unreachable!("the volume is an object");
    };
    for (key, new) in changes {
        fields.insert(*key, value(new));
    }
    described
}

/// The Multi-Attach io2 volume a `multi-attach-one` profile admits, with `changes` set over it.
pub(crate) fn multi_attach(changes: &[(&str, &str)]) -> Value {
    let mut base = vec![("VolumeType", r#""io2""#), ("MultiAttachEnabled", "true")];
    base.extend_from_slice(changes);
    volume(&base)
}

/// A describe reply that names `volumes`.
pub(crate) fn described(volumes: &[Value]) -> Value {
    let mut reply = json::Object::new();
    reply.insert("Volumes", Value::Array(volumes.to_vec()));
    Value::Object(reply)
}

/// The words of a call with the contract's region and JSON output appended.
pub(crate) fn request(words: &[&str]) -> Vec<OsString> {
    let mut request: Vec<OsString> = words.iter().map(OsString::from).collect();
    request.extend(["--region", "us-east-1", "--output", "json"].map(OsString::from));
    request
}

/// The reply `value`, or none, to a describe of the contract's volume, taking `takes`.
pub(crate) fn describe(value: Option<Value>, takes: f64) -> Reply {
    Reply {
        request: request(&["ec2", "describe-volumes", "--volume-ids", VOLUME]),
        value,
        takes: Duration::from_secs_f64(takes),
        teardown: Duration::ZERO,
    }
}

/// The reply to a describe that names `volume` alone, at once.
pub(crate) fn describes(volume: &Value) -> Reply {
    describe(Some(described(std::slice::from_ref(volume))), 0.0)
}

/// The reply `value`, or none, to a template's creation under any document and tag, taking `takes`.
pub(crate) fn create(value: Option<&str>, takes: f64) -> Reply {
    Reply {
        request: request(&[
            "fis",
            "create-experiment-template",
            "--cli-input-json",
            ANY,
            "--client-token",
            ANY,
        ]),
        value: value.map(super::value),
        takes: Duration::from_secs_f64(takes),
        teardown: Duration::ZERO,
    }
}

/// The creation's acknowledgement of the template `EXT1`.
pub(crate) const CREATED: &str = r#"{"experimentTemplate": {"id": "EXT1"}}"#;

/// The start's acknowledgement of the experiment `EXP1`.
pub(crate) const STARTED: &str = r#"{"experiment": {"id": "EXP1"}}"#;

/// The reply `value`, or none, to the start of the template `EXT1` under any token, taking `takes`.
pub(crate) fn start(value: Option<&str>, takes: f64) -> Reply {
    Reply {
        request: request(&[
            "fis",
            "start-experiment",
            "--experiment-template-id",
            "EXT1",
            "--client-token",
            ANY,
            "--tags",
            ANY,
        ]),
        value: value.map(super::value),
        takes: Duration::from_secs_f64(takes),
        teardown: Duration::ZERO,
    }
}

/// One episode's inputs and plane.
pub(crate) struct Scene {
    pub(crate) scratch: Folder,
    pub(crate) profiles: Value,
    pub(crate) contract: Value,
    pub(crate) name: Text,
    pub(crate) plane: Plane,
    pub(crate) aws_seconds: f64,
    pub(crate) poll: f64,
    pub(crate) environ: Environ,
    /// The command that starts the lane, [`LANE`] unless a case sets another.
    pub(crate) lane: String,
    pub(crate) reservation: Option<Reservation>,
    /// A signal store the run's record is armed over, where a case delivers a signal to the run.
    pub(crate) signals: Option<&'static Delivered>,
    /// Whether [`Scene::case`] has held a case for the run's start.
    pub(crate) held: bool,
    pub(crate) hardware: Option<PathBuf>,
    pub(crate) profiles_sha256: Option<String>,
    pub(crate) handle: Option<Handle>,
    pub(crate) episode: String,
    pub(crate) reserves: bool,
    pub(crate) profiles_bytes: Option<Vec<u8>>,
    pub(crate) unnamed: bool,
    pub(crate) custody_name: &'static str,
    /// The standard error of [`Scene::campaigned`] refuses each write whose bytes start with
    /// this text, once it has taken `err_passes` such writes.
    pub(crate) err_refused: Option<&'static str>,
    pub(crate) err_passes: usize,
}

/// What a run recorded: the receipt's section, the error it stopped with, and the episode's state.
#[derive(Debug)]
pub(crate) struct Ran {
    pub(crate) section: json::Object,
    pub(crate) stopped: Option<Stopped>,
    pub(crate) started: bool,
    pub(crate) lost_creation: Option<Text>,
    pub(crate) template_id: Option<Text>,
    pub(crate) requested_ns: Option<u64>,
    pub(crate) experiment_id: Option<Text>,
    pub(crate) launch_identity: Option<Value>,
    pub(crate) case_log: Option<PathBuf>,
    pub(crate) run_deadline: Option<f64>,
}

impl Ran {
    /// The section's member `key`, which must stand.
    pub(crate) fn get(&self, key: &str) -> &Value {
        self.section
            .get(key)
            .unwrap_or_else(|| panic!("the section holds {key}: {:?}", self.section))
    }

    /// The section's `verdict` and `first_failure`, the failure as text or empty where null.
    pub(crate) fn verdict(&self) -> (String, String) {
        let shown = |value: &Value| match value {
            Value::String(text) => text.to_str().expect("UTF-8").to_owned(),
            Value::Null => String::new(),
            other => panic!("a string or null, not {other:?}"),
        };
        (shown(self.get("verdict")), shown(self.get("first_failure")))
    }

    pub(crate) fn status(&self) -> String {
        self.text("status")
    }

    /// The section's member `key` as text.
    pub(crate) fn text(&self, key: &str) -> String {
        match self.get(key) {
            Value::String(text) => text.to_str().expect("UTF-8").to_owned(),
            other => panic!("{key} is a string, not {other:?}"),
        }
    }
}

impl Scene {
    /// The scene of `profile` with the base contract, a 2 s effect timeout, every profile's
    /// `duration_seconds` at 1, calls of 60 s, a poll of 0.05 s, and the mappings file binding the
    /// contract's volume. The plane's clock stands at [`T0`] and moves 1 ms at each reading.
    pub(crate) fn new(label: &str, profile: &str) -> Self {
        let scratch = Folder::new(label);
        let mappings = scratch.file(
            "mappings",
            format!("format=4\nnvme.volume={VOLUME}\nnvme.bdf=0000:00:1f.0\nnvme.kind=ebs\nnvme.pci=1d0f:8061\n").as_bytes(),
        );
        let mut profiles = profiles();
        if let Value::Object(file) = &mut profiles
            && let Some(Value::Object(declared)) = file.get_mut("profiles")
        {
            let names: Vec<String> = declared
                .iter()
                .map(|(name, _)| name.to_str().expect("UTF-8").to_owned())
                .collect();
            for name in names {
                if let Some(Value::Object(fields)) = declared.get_mut(&name) {
                    fields.insert("duration_seconds", value("1"));
                }
            }
        }
        let clock = Clock::at(T0);
        clock.step(Duration::from_millis(1));
        assert!(Path::new(ECHO).is_file(), "{ECHO} stands on this host");
        let bin = scratch.path().join("bin");
        std::fs::create_dir(&bin).expect("the scene's bin directory is made");
        std::os::unix::fs::symlink(ECHO, bin.join("git")).expect("the scene's git is linked");
        let environ = vec![
            (OsString::from("PATH"), bin.into_os_string()),
            (
                OsString::from("KESTRIKE_MAPPINGS"),
                mappings.into_os_string(),
            ),
        ];
        Self {
            scratch,
            profiles,
            contract: operator("2"),
            name: Text::from(profile),
            plane: Plane::new(clock, Vec::new()),
            aws_seconds: 60.0,
            poll: 0.05,
            environ,
            lane: LANE.to_owned(),
            reservation: None,
            signals: None,
            held: false,
            hardware: None,
            profiles_sha256: Some(PROFILES_SHA256.to_owned()),
            handle: None,
            episode: EPISODE.to_owned(),
            reserves: false,
            profiles_bytes: None,
            unnamed: false,
            custody_name: "custody",
            err_refused: None,
            err_passes: 0,
        }
    }

    /// The revision the scene's `git` gives: the words the run starts it with.
    pub(crate) fn revision() -> String {
        format!("-C {} rev-parse HEAD", tree().join("scripts").display())
    }

    /// Sets the scene's profile's member `key` to the JSON `new`.
    pub(crate) fn profile_set(&mut self, key: &str, new: &str) {
        let name = self.name.to_str().expect("UTF-8").to_owned();
        super::place(&mut self.profiles, &["profiles", &name, key], Some(new));
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        self.scratch.path().join(name)
    }

    fn hardware(&self) -> PathBuf {
        self.hardware.clone().unwrap_or_else(hardware_manifest)
    }

    /// The observer log the lane and the controller append to.
    pub(crate) fn log(&self) -> PathBuf {
        self.path("observer")
            .join(format!("{}.jsonl", self.episode))
    }

    /// The scene's custody directory. A case that sets `custody_name` to `artifacts` gives the
    /// receipts and the markers one directory.
    pub(crate) fn custody(&self) -> PathBuf {
        self.path(self.custody_name)
    }

    /// The custody marker of the episode.
    pub(crate) fn marker(&self) -> PathBuf {
        self.custody().join(format!("fis-{}.json", self.episode))
    }

    /// The mark `fis-<episode>.<suffix>` under the artifacts directory.
    pub(crate) fn mark(&self, suffix: &str) -> PathBuf {
        self.path("artifacts")
            .join(format!("fis-{}.{suffix}", self.episode))
    }

    /// The lane profile of the scene's profile.
    pub(crate) fn lane_profile(&self) -> String {
        let lane = member(
            &self.profiles,
            &["profiles", self.name.to_str().expect("UTF-8"), "lane"],
        );
        match member(lane, &["profile"]) {
            Value::String(profile) => profile.to_str().expect("UTF-8").to_owned(),
            other => panic!("a lane profile string, not {other:?}"),
        }
    }

    /// The words, the six added variables and the reservation's presence the run's start of the case
    /// names: the lane's words, `run`, the lane profile and role, the episode and the directories as
    /// given, and the hardware manifest. The sixth variable hands the case the first volume of the
    /// scene's contract.
    pub(crate) fn launch(&self) -> Started {
        let profile = member(
            &self.profiles,
            &["profiles", self.name.to_str().expect("UTF-8")],
        );
        let contract = check_operator(&self.contract).expect("the scene's contract is admitted");
        let patience = phase_bound(profile, &contract, self.aws_seconds).expect("the bound sums");
        let lane = self.lane_profile();
        let shown = |path: PathBuf| path.display().to_string();
        let (observer, artifacts, custody) = (
            shown(self.path("observer")),
            shown(self.path("artifacts")),
            shown(self.custody()),
        );
        let manifest = shown(self.hardware());
        let words = [
            "/usr/bin/env",
            "lane stand-in",
            "",
            "run",
            "--profile",
            &lane,
            "--role",
            "owner",
            "--episode",
            &self.episode,
            "--observer",
            &observer,
            "--artifacts",
            &artifacts,
            "--custody",
            &custody,
            "--manifest",
            &manifest,
        ];
        let timeout = match member(profile, &["timeout_io_us"]) {
            Value::Integer(whole) => whole.to_string(),
            other => panic!("a whole timeout, not {other:?}"),
        };
        let deadline = format!("{}", patience.ceil() as u64);
        let (started, ended, abandoned) = (
            shown(self.mark("started")),
            shown(self.mark("ended")),
            shown(self.mark("abandoned")),
        );
        let volume = contract
            .volumes()
            .first()
            .expect("the scene's contract names a volume")
            .to_str()
            .expect("UTF-8");
        Started::of(
            &words,
            &[
                ("KESTRIKE_FIS_TIMEOUT_US", &timeout),
                ("KESTRIKE_FIS_STARTED", &started),
                ("KESTRIKE_FIS_ENDED", &ended),
                ("KESTRIKE_FIS_ABANDONED", &abandoned),
                ("KESTRIKE_FIS_DEADLINE_SECONDS", &deadline),
                ("KESTRIKE_FIS_EXPECTED_VOLUME", volume),
            ],
            self.reservation.is_some() || self.reserves,
        )
    }

    /// Holds the case the run's start hands out for the launch [`Scene::launch`] names, and returns
    /// its handle.
    pub(crate) fn case(&mut self) -> Handle {
        let (case, handle) = Case::new(self.plane.clock.clone());
        let launch = self.launch();
        self.plane.hold(case, launch);
        self.held = true;
        self.handle = Some(handle.clone());
        handle
    }

    /// Gives the plane's calls `replies`, in order.
    pub(crate) fn replies(&mut self, replies: Vec<Reply>) {
        self.plane.calls = super::calls::Calls::new(replies);
    }

    /// The lane's event of `kind` and `ordinal` as a line of the observer log, stamped 1 ns.
    pub(crate) fn event(&self, kind: &str, ordinal: u64) -> Vec<u8> {
        self.event_stamped(kind, ordinal, 1)
    }

    /// The lane's event of `kind` and `ordinal`, stamped `monotonic_ns`, as a line of the observer log.
    pub(crate) fn event_stamped(&self, kind: &str, ordinal: u64, monotonic_ns: u64) -> Vec<u8> {
        let lane = self.lane_profile();
        let episode = &self.episode;
        format!(
            r#"{{"case": "case", "episode": "{episode}", "host": "h", "kind": "{kind}", "monotonic_ns": {monotonic_ns}, "ordinal": {ordinal}, "profile": "{lane}", "role": "owner", "wall_diagnostic": 1.0}}
"#
        )
        .into_bytes()
    }

    /// Posts the lane's `ready` event of `ordinal` to the observer log at `seconds` on the clock,
    /// stamped with that time in nanoseconds, as the lane stamps an event with its reading.
    pub(crate) fn ready_at(&self, seconds: f64, ordinal: u64) {
        let stamp = super::clock::nanoseconds(seconds);
        self.plane.clock.post_at(
            seconds,
            self.log(),
            Post::Append(self.event_stamped("ready", ordinal, stamp)),
        );
    }

    /// Builds the episode over the scene's inputs and hands it, or the error of its construction,
    /// to `body` with the plane and a record: unarmed, or armed over [`Scene::signals`] where set. A
    /// case of a later phase runs the episode in `body` and then its own phase on the episode the
    /// run left.
    pub(crate) fn with_episode<T>(
        &mut self,
        body: impl FnOnce(Result<&mut Episode<'_, Case>, Stopped>, &mut Plane, &mut Record<'_>) -> T,
    ) -> T {
        let contract = check_operator(&self.contract).expect("the scene's contract is admitted");
        let (observer, artifacts, custody) = (
            self.path("observer").into_os_string(),
            self.path("artifacts").into_os_string(),
            self.custody().into_os_string(),
        );
        let manifest = self.hardware();
        let lane = Text::from(self.lane.as_str());
        let top = tree();
        let invocation = Invocation {
            episode: self.episode.as_ref(),
            observer: &observer,
            artifacts: &artifacts,
            custody: &custody,
            hardware_manifest: &manifest,
            lane: &lane,
            aws_seconds: self.aws_seconds,
            poll: self.poll,
            top: &top,
            environ: &self.environ,
            reservation: self.reservation.as_ref(),
            profiles_sha256: self.profiles_sha256.as_deref(),
        };
        let manifest = check_manifest(&self.profiles).expect("the scene's profiles are admitted");
        let mut episode: Result<Episode<'_, Case>, Stopped> =
            Episode::new(&Disk, invocation, manifest, &self.name, &contract);
        let quiet = Delivered::new();
        let mut record = Record::new(self.signals.unwrap_or(&quiet));
        if self.signals.is_some() {
            record.arm();
        }
        body(
            episode.as_mut().map_err(|error| error.clone()),
            &mut self.plane,
            &mut record,
        )
    }

    /// The error the episode's construction ends with, or none where it is built.
    pub(crate) fn refused(&mut self) -> Option<Stopped> {
        self.with_episode(|episode, _, _| episode.err())
    }

    /// Builds the episode over the scene's inputs, holding a case where none is held, and runs it.
    ///
    /// # Panics
    ///
    /// Where the episode cannot be built.
    pub(crate) fn run(&mut self) -> Ran {
        if self.plane.starts.left() == 0 && !self.held {
            self.case();
        }
        self.run_over(&Disk)
    }

    /// Builds the episode over the scene's inputs and runs it over `files` with the cases the plane
    /// holds, none where the case held none.
    ///
    /// # Panics
    ///
    /// Where the episode cannot be built.
    pub(crate) fn run_over(&mut self, files: &impl Files) -> Ran {
        self.with_episode(|episode, plane, record| {
            let episode = episode.expect("the episode is built");
            let stopped = episode.run(plane, files, record).err();
            let Value::Object(receipt) = episode.section().receipt() else {
                unreachable!("a receipt is an object");
            };
            let Some(Value::Object(section)) = receipt.get("fis") else {
                unreachable!("a receipt holds its section");
            };
            Ran {
                section: section.clone(),
                stopped,
                started: episode.case().is_some(),
                lost_creation: episode.lost_creation().cloned(),
                template_id: episode.template_id().cloned(),
                requested_ns: episode.requested_ns(),
                experiment_id: episode.experiment_id().cloned(),
                launch_identity: episode.launch_identity().cloned(),
                case_log: episode.case_log().map(Path::to_path_buf),
                run_deadline: episode.deadlines().run(),
            }
        })
    }

    /// Each call's service and verb, in order.
    pub(crate) fn calls(&self) -> Vec<String> {
        self.plane
            .calls
            .log
            .iter()
            .map(|call| {
                let shown: Vec<_> = call.words[..2]
                    .iter()
                    .map(|w| w.to_string_lossy())
                    .collect();
                shown.join(" ")
            })
            .collect()
    }

    /// The value after `flag` in each call of `verb`, in order.
    pub(crate) fn sent(&self, verb: &str, flag: &str) -> Vec<String> {
        self.plane
            .calls
            .log
            .iter()
            .filter(|call| call.words[1] == verb)
            .map(|call| {
                let at = call
                    .words
                    .iter()
                    .position(|word| word == flag)
                    .unwrap_or_else(|| panic!("{verb} carries {flag}"));
                call.words[at + 1].to_string_lossy().into_owned()
            })
            .collect()
    }

    /// Each start's lane profile and role as a launch log's line: `<profile>/<role>`.
    pub(crate) fn launches(&self) -> Vec<String> {
        self.plane
            .starts
            .log
            .iter()
            .map(|started| {
                let after = |flag: &str| {
                    let at = started
                        .words
                        .iter()
                        .position(|word| word == flag)
                        .expect("the start names the flag");
                    started.words[at + 1].to_string_lossy().into_owned()
                };
                format!("{}/{}", after("--profile"), after("--role"))
            })
            .collect()
    }
}

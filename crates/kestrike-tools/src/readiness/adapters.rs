//! [`OwningJudges`] reads three kinds of evidence for the readiness judge through the judges that
//! own them: an acceptance inputs file through the acceptance judgment, a lane's evidence tree
//! through the acceptance judges' lane, and a fault-injection episode with its hardware lane
//! receipt through the hardware lane's profile judge. The other four reads of [`Judges`], with
//! `seen` and `forget`, are the first adapters' ([`Adapters`]), and so are `opened` and `trees`.
//! With the caller's authority, the adapters read the files and walk the trees their caller names.

use std::fs;
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use super::{Adapters, Committed, Context, Judges, failed_injection, filled, lane_events};
use crate::acceptance;
use crate::hardware_lane::{self, check_manifest};
use crate::hit_gate::binding::got;
use crate::hit_gate::{Kind, Lane, Refusal};
use crate::json::{Integer, Object, Value};
use crate::measurement_frame::{canonical, digest, text as nonempty};
use crate::ownership::ignored;
use crate::python::{self, equal, repr, same, str_of};
use crate::recovery_packages;
use crate::text::{Text, text};

/// [`OwningJudges::fis`] reads the `fis` section of an episode receipt whose `envelope` equals
/// this value.
pub static FIS_ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", Value::String(Text::from("fis")));
    Value::Object(envelope)
});

/// The hardware lane's check of its registry rows against the manifest's `profiles`, which it is
/// handed. [`hardware_lane::Error::Refused`] is the lane's refusal of its manifest, and every
/// other error is a fault.
pub type Registry<'r> = dyn Fn(&Value) -> Result<(), hardware_lane::Error> + 'r;

type Read<'r> = dyn FnMut(&Text, &str) -> Result<(Vec<u8>, Text), Refusal> + 'r;

const EPISODE: &str = "fault-injection receipt";
const LANE_RECEIPT: &str = "hardware lane receipt";
const EVIDENCE_FILE: &str = "acceptance evidence file";

/// The platform rows, the profiles and the SHA-256 of the pinned hardware manifest that the
/// hardware lane admitted.
struct Manifest {
    platforms: Value,
    profiles: Object,
    sha256: Text,
}

/// `OwningJudges` holds the first adapters, the acceptance judges that `new` takes from its
/// builder, and the hardware manifest once the hardware lane has admitted it.
pub struct OwningJudges<'a> {
    adapters: Adapters<'a>,
    ctx: &'a Committed,
    hardware: Hardware<'a>,
    owning: &'a Object,
    acceptance_key: &'a str,
    judges: Box<dyn acceptance::Judges + 'a>,
}

/// The hardware lane's side of a fault-injection judgment: the lane's profile judgment, its check
/// of its registry rows, and the pinned manifest that the lane admitted, kept for later calls.
/// Later calls read the kept manifest in place of their context's pinned bytes, so one `Hardware`
/// serves the judgments of one [`Context`] whose `hardware_profiles_sha256` bytes stay unchanged
/// while the `Hardware` is reused; a caller that changes those bytes builds a new `Hardware`.
pub struct Hardware<'a> {
    lane: &'a Lane<'a>,
    registry: &'a Registry<'a>,
    manifest: Option<Manifest>,
}

impl<'a> Hardware<'a> {
    /// `new` starts with no manifest, so the first judgment that reads the manifest parses and
    /// checks it.
    pub fn new(lane: &'a Lane<'a>, registry: &'a Registry<'a>) -> Self {
        Self {
            lane,
            registry,
            manifest: None,
        }
    }
}

impl<'a> OwningJudges<'a> {
    /// `new` holds `adapters` and reads from them the committed context, the hardware lane's
    /// judgment and the owning map that `OwningJudges` uses for its judgments. It holds
    /// `acceptance_key` as the acceptance judge's name in that map and `registry` as the hardware
    /// lane's check of its registry. It calls `judges` once, with the context's `acceptance_ctx`
    /// and `log`, and keeps the acceptance judges it returns; [`OwningJudges::acceptance`] passes
    /// [`acceptance::judge`] those judges with that same `acceptance_ctx`. The lane and the digests
    /// the acceptance judges use come from the captures of `judges` and must match the lane of
    /// `adapters` and the digests of its owning map.
    pub fn new(
        adapters: Adapters<'a>,
        acceptance_key: &'a str,
        judges: impl FnOnce(&'a acceptance::Context, &'a Value) -> Box<dyn acceptance::Judges + 'a>,
        registry: &'a Registry<'a>,
    ) -> Self {
        let (ctx, profile_lane, owning) = (adapters.ctx(), adapters.lane(), adapters.owning());
        let judges = judges(&ctx.acceptance_ctx, &ctx.log);
        Self {
            adapters,
            ctx,
            hardware: Hardware::new(profile_lane, registry),
            owning,
            acceptance_key,
            judges,
        }
    }

    /// `adapters` returns the first adapters, whose `opened` and `trees` hold what every call of
    /// either value recorded.
    pub fn adapters(&self) -> &Adapters<'a> {
        &self.adapters
    }

    /// `acceptance` reads the acceptance inputs file `path` and parses it. Where the inputs are an
    /// object, it records with [`Adapters::tree`] the nonempty text `evidence` of each object of a
    /// list `lanes`, then with [`Adapters::evidence`] each nonempty text among `sizing` and the
    /// values of an object `packages` or `comparisons`, in that order. It passes
    /// [`acceptance::judge`] the context's acceptance record, the inputs, the acceptance context,
    /// the acceptance judges and, as `judge_sha256`, the entry of the owning map
    /// ([`Adapters::owning`]) under the acceptance judge's name. It returns `{receipt, revision,
    /// identity}`: that receipt, its `revision`, and
    /// `identity` with `inputs_sha256`, `receipt_sha256` as [`canonical`] gives it and the
    /// receipt's `accepted`.
    ///
    /// # Errors
    ///
    /// `acceptance` passes on the refusals of [`Adapters::read`], [`recovery_packages::parse`],
    /// [`Adapters::tree`], [`Adapters::evidence`] and [`acceptance::judge`]. It returns a
    /// [`Refusal::fault`] where the pinned acceptance record is absent, the pinned files hold
    /// `acceptance_sha256` other than once, the owning map holds no text under the acceptance
    /// judge's name, or the receipt holds no `revision` or no `accepted`.
    pub fn acceptance(&mut self, path: &Text) -> Result<Value, Refusal> {
        const WHAT: &str = "acceptance inputs file";
        let (data, inputs_sha256) = Self::took(&mut self.adapters, path, WHAT)?;
        let inputs = recovery_packages::parse(&data, &Text::from(WHAT))?;
        drop(data);
        if let Value::Object(named) = &inputs {
            let mut files = vec![got(named, "sizing")];
            for key in ["packages", "comparisons"] {
                if let Some(Value::Object(paths)) = named.get(key) {
                    files.extend(paths.iter().map(|(_, file)| file));
                }
            }
            if let Some(Value::Array(lanes)) = named.get("lanes") {
                for lane in lanes {
                    if let Value::Object(lane) = lane
                        && let evidence @ Value::String(tree) = got(lane, "evidence")
                        && nonempty(evidence)
                    {
                        self.adapters.tree(tree)?;
                    }
                }
            }
            for file in files {
                if let Value::String(evidence_file) = file
                    && nonempty(file)
                {
                    self.adapters.evidence(evidence_file, EVIDENCE_FILE)?;
                }
            }
        }
        let record_sha256 = Text::from(python::hexdigest(pinned_file(
            &self.ctx.context,
            "acceptance_sha256",
        )?));
        let judge_sha256 = owned(self.owning, self.acceptance_key)?;
        let receipt = Value::Object(acceptance::judge(
            &self.ctx.context.acceptance,
            &inputs,
            &self.ctx.acceptance_ctx,
            self.judges.as_mut(),
            &record_sha256,
            &inputs_sha256,
            judge_sha256,
        )?);
        let revision = subscript(&receipt, "revision", "the acceptance receipt")?.clone();
        let mut identity = Object::new();
        identity.insert("inputs_sha256", Value::String(inputs_sha256));
        identity.insert("receipt_sha256", Value::String(canonical(&receipt).into()));
        let accepted = subscript(&receipt, "accepted", "the acceptance receipt")?.clone();
        identity.insert("accepted", accepted);
        let mut result = Object::new();
        result.insert("receipt", receipt);
        result.insert("revision", revision);
        result.insert("identity", Value::Object(identity));
        Ok(Value::Object(result))
    }

    /// `lane` records the evidence tree `evidence` with [`Adapters::tree`], walks it from its root
    /// down, then reads and parses the `receipt.json` of the resolved root, whose digest `seen`
    /// records under that joined path. A receipt of another revision than
    /// `revision` gives `{obligations, refusals, revision, receipt_sha256, judge_sha256}` at once,
    /// with empty obligations and refusals, the receipt's revision and digest, and a null
    /// `judge_sha256`. A receipt of `revision` gives the acceptance judges'
    /// [`lane`](acceptance::Judges::lane) with its `revision` set to the receipt's.
    ///
    /// # Errors
    ///
    /// In order: the refusal of [`Adapters::tree`]; `lane evidence <repr> is no directory`; the
    /// walk's `lane evidence <repr> holds a directory that cannot be listed: <error>` and
    /// `lane evidence <repr> holds <entry>, a symbolic link or special file`, `<entry>` being the
    /// [`Text::repr`] of the first such entry's path under the root, the entries of each directory
    /// taken by name ahead of the directories below it; the refusals of the read, which write the
    /// joined path as `PosixPath(<path>)`, `<path>` being its [`Text::repr`], and of the parse;
    /// `the lane receipt of <repr> is no object naming a revision`; and the refusal of the
    /// acceptance judges' lane. In each sentence that names the lane evidence, `<repr>` is the
    /// [`Text::repr`] of `evidence`. A status read that fails with `ENOENT`, `ENOTDIR`, `EBADF` or
    /// `ELOOP` makes the root no directory and an entry a symbolic link or special file; a status
    /// read that fails with another error is a [`Refusal::fault`], as is a credit of the
    /// acceptance judges that is no object.
    pub fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        let root = self.adapters.tree(evidence)?;
        let lane = text!("lane evidence ", evidence.repr());
        if !directory(&root)? {
            return Err(Refusal::refused(text!(lane, " is no directory")));
        }
        walk(&root, &lane)?;
        let path = Text::from_os(root.join("receipt.json").as_os_str());
        let (data, receipt_sha256) = Self::took(&mut self.adapters, &path, "lane receipt")
            .map_err(|refusal| posix(refusal, &path))?;
        let receipt = recovery_packages::parse(&data, &Text::from("lane receipt"))?;
        drop(data);
        let cited = match &receipt {
            Value::Object(receipt) => got(receipt, "revision"),
            _ => &Value::Null,
        };
        let Value::String(cited) = cited else {
            return Err(Refusal::refused(text!(
                "the lane receipt of ",
                evidence.repr(),
                " is no object naming a revision"
            )));
        };
        if cited != revision {
            let mut result = Object::new();
            result.insert("obligations", Value::Array(Vec::new()));
            result.insert("refusals", Value::Array(Vec::new()));
            result.insert("revision", Value::String(cited.clone()));
            result.insert("receipt_sha256", Value::String(receipt_sha256));
            result.insert("judge_sha256", Value::Null);
            return Ok(Value::Object(result));
        }
        let credit = self.judges.lane(job, module, evidence, revision)?;
        let Value::Object(mut credit) = credit else {
            return Err(Refusal::fault(text!(
                "the acceptance judges' lane credit is of type ",
                python::type_name(&credit),
                ", which takes no revision"
            )));
        };
        credit.insert("revision", Value::String(cited.clone()));
        Ok(Value::Object(credit))
    }

    /// `manifest` returns the platform rows, the profiles and the SHA-256 of the pinned hardware
    /// manifest's bytes. The first call that passes parses the bytes, checks the document with
    /// [`check_manifest`] and its `profiles` with the registry's check, and keeps the three; each
    /// later call returns them. A call that fails keeps nothing, so the next call checks again.
    ///
    /// # Errors
    ///
    /// The refusal of [`recovery_packages::parse`], and `hardware manifest is not JSON: the JSON
    /// object must be str, bytes or bytearray, not NoneType` where the pinned files hold
    /// `hardware_profiles_sha256` once with no bytes; `the hardware lane refuses its manifest:
    /// <sentence>` with the sentence of a refusal of [`check_manifest`] or of the registry's check;
    /// a [`Refusal::fault`] where the pinned files hold `hardware_profiles_sha256` other than once,
    /// or where [`check_manifest`] or the registry's check fails with another kind of error.
    pub fn manifest(&mut self) -> Result<(&Value, &Object, &Text), Refusal> {
        let kept = checked(
            &mut self.hardware.manifest,
            &self.ctx.context,
            self.hardware.registry,
        )?;
        Ok((&kept.platforms, &kept.profiles, &kept.sha256))
    }

    /// `fis` reads and parses the episode receipt `files.episode` and takes its `fis` section.
    /// Where `files.lane` is null, it returns `{episode, lane, identity}` for an episode that
    /// [`failed_injection`] reads as failed, `lane` false and `identity` with `episode_sha256`.
    /// Otherwise it reads and parses the hardware lane receipt `files.lane` and binds the episode
    /// to the receipt's `hardware` section by the episode's name, the pinned profile's lane
    /// profile and role, and the envelope. It then lists the drift of the episode from the pinned
    /// profile, in this order: its `action`, its test timeout, and its `profile_sha256`, its
    /// `fis_profiles_sha256` and the section's `manifest_sha256` where each is a [`digest`],
    /// against the [`canonical`] digest of the pinned profile, the SHA-256 of the pinned profiles
    /// file and the manifest's digest. It returns `{episode, lane, revision, reasons, drift,
    /// lane_manifest, profile_sha256, fis_profiles_sha256, observed, identity}`: `lane` is true,
    /// `revision` the section's, `reasons` the lane function's over the manifest's platform rows,
    /// the role's profile, the lane receipt, the manifest's digest and the argument `revision`,
    /// `observed` the
    /// [`lane_events`] of the section, and `identity` gains `lane_sha256`. `lane_manifest` is the
    /// section's `manifest_sha256` as the lane receipt holds it, `profile_sha256` the
    /// [`canonical`] digest of the pinned profile and `fis_profiles_sha256` the SHA-256 of the
    /// pinned profiles file's bytes. `files` and the profiles of the committed context nest within
    /// [`crate::json::MAX_DEPTH`] levels.
    ///
    /// # Errors
    ///
    /// In order: the refusals of the episode's read and parse, a path that is no text giving
    /// `<what> <path> is unreadable: open: path should be string, bytes or os.PathLike, not
    /// <type>`, `<path>` being the [`python::repr`] of the path; `the fault-injection receipt is no
    /// <envelope> envelope with a text profile, episode, status and verdict`, `<envelope>` being
    /// the [`python::repr`] of [`FIS_ENVELOPE`]; `the episode receipt is profile <named>, not
    /// <profile>`, `<named>` being the [`Text::repr`] of the episode's profile and `<profile>` the
    /// argument `profile`; with a null lane, `the episode reads <status> <verdict> and names no
    /// lane receipt`; the refusals of the lane receipt's read and parse; `the lane receipt is
    /// episode <cited>, not the fault-injection episode <name>`, both by [`python::repr`]; `the
    /// lane receipt is no hardware lane receipt of profile <lane profile> role <role>`, the pinned
    /// profile's lane profile and role as [`python::str_of`] writes them; and the refusals and
    /// faults of [`OwningJudges::manifest`]. A [`Refusal::fault`] stands where `files` holds no
    /// `episode` or `lane`, the context's profiles hold no profile `profile`, the
    /// pinned profile holds no lane profile, role, `action` or `timeout_io_us`, the manifest holds
    /// no profile of the role's profile name or that name is no text, the pinned files hold
    /// `fis_profiles_sha256` other than once or its file is absent, [`failed_injection`] or
    /// [`lane_events`] faults, or the lane function returns an error.
    pub fn fis(
        &mut self,
        profile: &Text,
        files: &Value,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        let adapters = &mut self.adapters;
        fis_episode(
            &self.ctx.context,
            &mut self.hardware,
            &mut |path, what| Self::took(adapters, path, what),
            profile,
            files,
            revision,
        )
    }
}

/// `fis_episode` gives what [`OwningJudges::fis`] gives, reading the profiles and the pinned files
/// of `context` and judging with the lane, the registry check and the kept manifest of `hardware`.
/// `read` returns the file's bytes and their SHA-256 for a path and the subject that names the file
/// in a refusal. `read` opens every file the judgment reads, so a caller that needs a record of those
/// files keeps it in `read`. `files` and the profiles of `context` nest within
/// [`crate::json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// `fis_episode` follows the error order of [`OwningJudges::fis`], with the refusals of `read` at
/// the steps that read a file. It refuses a path that is no text before it calls `read`.
pub fn fis_episode(
    context: &Context,
    hardware: &mut Hardware<'_>,
    read: &mut Read<'_>,
    profile: &Text,
    files: &Value,
    revision: &Text,
) -> Result<Value, Refusal> {
    let &mut Hardware {
        lane: profile_lane,
        registry,
        ref mut manifest,
    } = hardware;
    let mut took = |path: &Value, what: &str| {
        let Value::String(path) = path else {
            return Err(Refusal::refused(text!(
                what,
                " ",
                repr(path),
                " is unreadable: open: path should be string, bytes or os.PathLike, not ",
                python::type_name(path)
            )));
        };
        read(path, what)
    };
    let (data, episode_sha256) = took(subscript(files, "episode", "the fis files")?, EPISODE)?;
    let mut receipt = recovery_packages::parse(&data, &Text::from(EPISODE))?;
    drop(data);
    let episode = match &mut receipt {
        Value::Object(receipt) if equal(got(receipt, "envelope"), &FIS_ENVELOPE) => {
            receipt.remove("fis").unwrap_or(Value::Null)
        }
        _ => Value::Null,
    };
    let Value::Object(fields) = &episode else {
        return Err(unenveloped());
    };
    let field = |key: &str| match fields.get(key) {
        Some(Value::String(field)) => Some(field),
        _ => None,
    };
    let (Some(named), Some(name), Some(status), Some(verdict)) = (
        field("profile"),
        field("episode"),
        field("status"),
        field("verdict"),
    ) else {
        return Err(unenveloped());
    };
    if named != profile {
        return Err(Refusal::refused(text!(
            "the episode receipt is profile ",
            named.repr(),
            ", not ",
            profile
        )));
    }
    let profiles = subscript(&context.fis, "profiles", "the fault-injection profiles")?;
    let pinned = keyed(profiles, profile, "the fault-injection profiles")?;
    let mut identity = Object::new();
    identity.insert("episode_sha256", Value::String(episode_sha256));
    let lane_path = subscript(files, "lane", "the fis files")?;
    if matches!(lane_path, Value::Null) {
        if !failed_injection(&episode)? {
            return Err(Refusal::refused(text!(
                "the episode reads ",
                status,
                " ",
                verdict,
                " and names no lane receipt"
            )));
        }
        let mut result = Object::new();
        result.insert("episode", episode);
        result.insert("lane", Value::Bool(false));
        result.insert("identity", Value::Object(identity));
        return Ok(Value::Object(result));
    }
    let (data, lane_sha256) = took(lane_path, LANE_RECEIPT)?;
    let lane = recovery_packages::parse(&data, &Text::from(LANE_RECEIPT))?;
    drop(data);
    let lane_object = match &lane {
        Value::Object(lane) => Some(lane),
        _ => None,
    };
    let section = lane_object.map_or(&Value::Null, |lane| got(lane, "hardware"));
    let episode_name = Value::String(name.clone());
    let bound = match section {
        Value::Object(hardware) => Some(hardware),
        _ => None,
    };
    let Some(hardware) = bound
        .filter(|hardware| filled(&episode_name) && equal(got(hardware, "episode"), &episode_name))
    else {
        let cited = bound.map_or(&Value::Null, |hardware| got(hardware, "episode"));
        return Err(Refusal::refused(text!(
            "the lane receipt is episode ",
            repr(cited),
            ", not the fault-injection episode ",
            name.repr()
        )));
    };
    let lane_of = subscript(pinned, "lane", "the pinned profile")?;
    let role_profile = subscript(lane_of, "profile", "the pinned profile's lane")?;
    let role = subscript(lane_of, "role", "the pinned profile's lane")?;
    let enveloped =
        lane_object.is_some_and(|lane| equal(got(lane, "envelope"), &hardware_lane::ENVELOPE));
    if !enveloped
        || !same(got(hardware, "profile"), role_profile)
        || !same(got(hardware, "role"), role)
    {
        return Err(Refusal::refused(text!(
            "the lane receipt is no hardware lane receipt of profile ",
            str_of(role_profile),
            " role ",
            str_of(role)
        )));
    }
    let kept = checked(manifest, context, registry)?;
    let ran_timeout = match got(fields, "timeouts") {
        Value::Object(timeouts) => got(timeouts, "test_timeout_io_us"),
        _ => &Value::Null,
    };
    let lane_manifest = got(hardware, "manifest_sha256");
    let profile_sha256 = Text::from(canonical(pinned));
    let whole = Text::from(python::hexdigest(pinned_file(
        context,
        "fis_profiles_sha256",
    )?));
    let mut drift = Vec::new();
    let action = got(fields, "action");
    let pinned_action = subscript(pinned, "action", "the pinned profile")?;
    if !equal(action, pinned_action) {
        drift.push(text!(
            "the episode ran ",
            repr(action),
            ", not the pinned profile's ",
            repr(pinned_action)
        ));
    }
    let timeout = subscript(pinned, "timeout_io_us", "the pinned profile")?;
    if !equal(ran_timeout, timeout) {
        drift.push(text!(
            "the episode's test timeout is ",
            repr(ran_timeout),
            " us, not the pinned ",
            str_of(timeout)
        ));
    }
    let mut digest_drift = |cited: &Value, sentence: &str, held: &Text| {
        if digest(cited) && !equal(cited, &Value::String(held.clone())) {
            drift.push(text!(sentence, str_of(cited), ", not the pinned ", held));
        }
    };
    digest_drift(
        got(fields, "profile_sha256"),
        "the episode ran profile definition ",
        &profile_sha256,
    );
    digest_drift(
        got(fields, "fis_profiles_sha256"),
        "the episode ran under fault-injection manifest ",
        &whole,
    );
    digest_drift(
        lane_manifest,
        "the lane receipt ran under manifest ",
        &kept.sha256,
    );
    let Value::String(hardware_profile) = role_profile else {
        return Err(Refusal::fault(text!(
            "the manifest's profiles are keyed by text, not by ",
            repr(role_profile)
        )));
    };
    let Some(manifest_profile) = kept.profiles.get_text(hardware_profile) else {
        return Err(Refusal::fault(text!(
            "the manifest holds no profile ",
            hardware_profile.repr()
        )));
    };
    let reasons = profile_lane(
        &kept.platforms,
        hardware_profile,
        manifest_profile,
        std::slice::from_ref(&lane),
        &kept.sha256,
        revision,
    )
    .map_err(Refusal::fault)?;
    let observed = lane_events(section)?;
    identity.insert("lane_sha256", Value::String(lane_sha256));
    let mut result = Object::new();
    result.insert("episode", episode);
    result.insert("lane", Value::Bool(true));
    result.insert("revision", got(hardware, "revision").clone());
    result.insert("reasons", texts(reasons));
    result.insert("drift", texts(drift));
    result.insert("lane_manifest", lane_manifest.clone());
    result.insert("profile_sha256", Value::String(profile_sha256));
    result.insert("fis_profiles_sha256", Value::String(whole));
    result.insert("observed", Value::Array(observed));
    result.insert("identity", Value::Object(identity));
    Ok(Value::Object(result))
}

impl<'a> OwningJudges<'a> {
    /// `took` reads the file `path` names with [`Adapters::read`] and returns its bytes with their
    /// SHA-256, the digest `seen` records under `path`.
    fn took(
        adapters: &mut Adapters<'a>,
        path: &Text,
        what: &str,
    ) -> Result<(Vec<u8>, Text), Refusal> {
        let data = adapters.read(path, what)?;
        let digest = match adapters.seen().get_text(path) {
            Some(Value::String(digest)) => digest.clone(),
            _ => {
                return Err(Refusal::fault(text!(
                    "seen holds no digest of ",
                    path.repr()
                )));
            }
        };
        Ok((data, digest))
    }
}

/// The `lane`, `acceptance` and `fis` calls are [`OwningJudges`]' own; the other four, `seen` and
/// `forget` are those of its [`Adapters`].
impl Judges for OwningJudges<'_> {
    fn lane(
        &mut self,
        job: &Text,
        module: Option<&Text>,
        evidence: &Text,
        revision: &Text,
    ) -> Result<Value, Refusal> {
        OwningJudges::lane(self, job, module, evidence, revision)
    }

    fn acceptance(&mut self, path: &Text) -> Result<Value, Refusal> {
        OwningJudges::acceptance(self, path)
    }

    fn hit_gate(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.adapters.hit_gate(path)
    }

    fn fis(&mut self, profile: &Text, files: &Value, revision: &Text) -> Result<Value, Refusal> {
        OwningJudges::fis(self, profile, files, revision)
    }

    fn gameday(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.adapters.gameday(path)
    }

    fn rerun(&mut self, evidence: Option<&Text>) -> Result<Value, Refusal> {
        self.adapters.rerun(evidence)
    }

    fn rehearsal(&mut self, path: &Text) -> Result<Value, Refusal> {
        self.adapters.rehearsal(path)
    }

    fn forget(&mut self) {
        self.adapters.forget();
    }

    fn seen(&self) -> &Object {
        self.adapters.seen()
    }
}

/// `checked` fills `slot` with the pinned manifest once the hardware lane admits it, and leaves
/// `slot` empty where a step refuses, so the next call runs every step again.
fn checked<'m>(
    slot: &'m mut Option<Manifest>,
    context: &Context,
    registry: &Registry<'_>,
) -> Result<&'m Manifest, Refusal> {
    match slot {
        Some(kept) => Ok(kept),
        None => Ok(slot.insert(admitted(context, registry)?)),
    }
}

fn admitted(context: &Context, registry: &Registry<'_>) -> Result<Manifest, Refusal> {
    const WHAT: &str = "hardware manifest";
    let refuses = |sentence: &Text| {
        Refusal::refused(text!("the hardware lane refuses its manifest: ", sentence))
    };
    let Some(data) = pinned_slot(context, "hardware_profiles_sha256")? else {
        return Err(Refusal::refused(text!(
            WHAT,
            " is not JSON: the JSON object must be str, bytes or bytearray, not NoneType"
        )));
    };
    let document = recovery_packages::parse(data, &Text::from(WHAT))?;
    let lane_error = |error: hardware_lane::Error, check: &str| match error {
        hardware_lane::Error::Refused(sentence) => refuses(&sentence),
        error => Refusal::fault(text!(
            "the hardware lane's check of its ",
            check,
            " failed: ",
            error.to_string()
        )),
    };
    let platforms = check_manifest(&document)
        .map_err(|error| lane_error(error, "manifest"))?
        .clone();
    let profiles = match &document {
        Value::Object(top) => got(top, "profiles"),
        _ => &Value::Null,
    };
    let Value::Object(listed) = profiles else {
        return Err(Refusal::fault(text!(
            "the admitted manifest's profiles are of type ",
            python::type_name(profiles)
        )));
    };
    registry(profiles).map_err(|error| lane_error(error, "registry"))?;
    Ok(Manifest {
        platforms: Value::Object(platforms),
        profiles: listed.clone(),
        sha256: Text::from(python::hexdigest(data)),
    })
}

/// `posix` writes the lane receipt's path in a refusal of its read as `PosixPath(<repr>)`, the
/// form a read of the joined path object names it by.
fn posix(refusal: Refusal, path: &Text) -> Refusal {
    let lead = text!("lane receipt ", path.repr());
    let sentence = refusal.sentence();
    if !sentence.starts_with(&lead) {
        return refusal;
    }
    let mut rewritten = text!("lane receipt PosixPath(", path.repr(), ")");
    rewritten.push_range(sentence, lead.as_bytes().len()..sentence.as_bytes().len());
    match refusal.kind() {
        Kind::Refused => Refusal::refused(rewritten),
        Kind::Fault => Refusal::fault(rewritten),
    }
}

fn unread(path: &Path, error: &io::Error) -> Refusal {
    Refusal::fault(text!(
        "the walk reads no status of ",
        Text::from_os(path.as_os_str()).repr(),
        ": ",
        error.to_string()
    ))
}

fn directory(root: &Path) -> Result<bool, Refusal> {
    match fs::metadata(root) {
        Ok(status) => Ok(status.is_dir()),
        Err(error) if ignored(&error) => Ok(false),
        Err(error) => Err(unread(root, &error)),
    }
}

/// `walk` judges every entry of a directory, in name order, before it walks the directories
/// below it, so its refusal names an entry of the root ahead of any entry deeper down.
fn walk(root: &Path, lane: &Text) -> Result<(), Refusal> {
    let unlisted = |error: io::Error| {
        Refusal::refused(text!(
            lane,
            " holds a directory that cannot be listed: ",
            error.to_string()
        ))
    };
    let mut pending = vec![root.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let mut names = Vec::new();
        for entry in fs::read_dir(&folder).map_err(unlisted)? {
            names.push(entry.map_err(unlisted)?.file_name());
        }
        names.sort();
        let mut below = Vec::new();
        for name in names {
            let entry = folder.join(name);
            let special = match fs::symlink_metadata(&entry) {
                Ok(status) => {
                    let kind = status.file_type();
                    if kind.is_dir() {
                        below.push(entry.clone());
                    }
                    kind.is_symlink() || !(kind.is_file() || kind.is_dir())
                }
                Err(error) if ignored(&error) => true,
                Err(error) => return Err(unread(&entry, &error)),
            };
            if special {
                let under = entry.strip_prefix(root).unwrap_or(&entry);
                return Err(Refusal::refused(text!(
                    lane,
                    " holds ",
                    Text::from_os(under.as_os_str()).repr(),
                    ", a symbolic link or special file"
                )));
            }
        }
        pending.extend(below.into_iter().rev());
    }
    Ok(())
}

fn subscript<'v>(value: &'v Value, key: &str, what: &str) -> Result<&'v Value, Refusal> {
    match value {
        Value::Object(members) => members
            .get(key)
            .ok_or_else(|| Refusal::fault(text!(what, " has no member ", key))),
        other => Err(Refusal::fault(text!(
            what,
            " is of type ",
            python::type_name(other),
            ", which has no member ",
            key
        ))),
    }
}

fn keyed<'v>(value: &'v Value, key: &Text, what: &str) -> Result<&'v Value, Refusal> {
    match value {
        Value::Object(members) => members
            .get_text(key)
            .ok_or_else(|| Refusal::fault(text!(what, " have no member ", key.repr()))),
        other => Err(Refusal::fault(text!(
            what,
            " are of type ",
            python::type_name(other),
            ", which has no member ",
            key.repr()
        ))),
    }
}

fn owned<'o>(owning: &'o Object, name: &str) -> Result<&'o Text, Refusal> {
    match owning.get(name) {
        Some(Value::String(digest)) => Ok(digest),
        _ => Err(Refusal::fault(text!(
            "the owning judges hold no digest under ",
            name
        ))),
    }
}

fn pinned_slot<'c>(context: &'c Context, key: &str) -> Result<Option<&'c [u8]>, Refusal> {
    let mut held = context.files.iter().filter(|(name, _)| *name == key);
    match (held.next(), held.next()) {
        (Some((_, data)), None) => Ok(data.as_deref()),
        (None, _) => Err(Refusal::fault(text!(
            "the pinned files hold no member ",
            key
        ))),
        (Some(_), Some(_)) => Err(Refusal::fault(text!(
            "the pinned files hold the member ",
            key,
            " twice"
        ))),
    }
}

fn pinned_file<'c>(context: &'c Context, key: &str) -> Result<&'c [u8], Refusal> {
    pinned_slot(context, key)?
        .ok_or_else(|| Refusal::fault(text!("the pinned file of ", key, " is absent")))
}

fn unenveloped() -> Refusal {
    Refusal::refused(text!(
        "the fault-injection receipt is no ",
        repr(&FIS_ENVELOPE),
        " envelope with a text profile, episode, status and verdict"
    ))
}

fn texts(texts: Vec<Text>) -> Value {
    Value::Array(texts.into_iter().map(Value::String).collect())
}

#[cfg(test)]
#[path = "adapters_tests.rs"]
mod tests;

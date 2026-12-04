//! [`Episode`], one FIS episode's state, which the run of [`Episode::run`] and the phases after it
//! read and record.
//!
//! [`Episode::new`] rejects a profile name the profiles file declares no profile under, then a link
//! at the observer log's path or at the receipt's path, and resolves
//! the artifacts directory once, so each mark keeps its own name under the resolved directory and a
//! link at that name reads as a link. It reads the profiles file, the kernel's NVMe timeout and the
//! hardware manifest, and makes and changes no file.
//!
//! The directories of an [`Invocation`] are the caller's own: the run writes and removes files under
//! them by name with the caller's authority and checks no owner.

use std::ffi::OsStr;
use std::fmt;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use super::constants::ATTACHMENT_MODES;
use super::deadline::Deadlines;
use super::error::{Error, Rejected};
use super::failure::{Failure, SystemError};
use super::lane_role::close_seconds;
use super::marker::{Marker, Progress};
use super::marks::{Marks, observer};
use super::operator::Operator;
use super::profiles::Manifest;
use super::section::{NVME_IO_TIMEOUT, Opening, Section, kernel_timeout};
use super::targets::least_latency;
use super::template::Binding;
use super::whole::{episode_file, is_symlink};
use crate::environ::Environ;
use crate::hardware_host::{BOOT_ID, Observer, Reservation};
use crate::host_stop::Files;
use crate::json::Value;
use crate::text::{Text, text};

/// The controller's arguments and environment that an episode reads.
#[derive(Clone, Copy)]
pub struct Invocation<'a> {
    /// One file name component, which the caller admits with
    /// [`episode_name`](crate::hardware_lane::episode_name).
    pub episode: &'a OsStr,
    pub observer: &'a OsStr,
    /// The directory of the receipt, the marks and the case's log.
    pub artifacts: &'a OsStr,
    pub custody: &'a OsStr,
    pub hardware_manifest: &'a Path,
    /// The command that starts the lane, split by the shell's rules.
    pub lane: &'a Text,
    pub aws_seconds: f64,
    pub poll: f64,
    /// The checkout's top: `git rev-parse HEAD` in its `scripts` directory is the launch identity's
    /// revision.
    pub top: &'a Path,
    pub environ: &'a Environ,
    /// The host reservation, where the controller holds one; the case starts holding it.
    pub reservation: Option<&'a Reservation>,
    pub profiles_sha256: Option<&'a str>,
}

/// The environment's count of variables in place of its values, which can hold credentials.
impl fmt::Debug for Invocation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Invocation")
            .field("episode", &self.episode)
            .field("observer", &self.observer)
            .field("artifacts", &self.artifacts)
            .field("custody", &self.custody)
            .field("hardware_manifest", &self.hardware_manifest)
            .field("lane", &self.lane)
            .field("aws_seconds", &self.aws_seconds)
            .field("poll", &self.poll)
            .field("top", &self.top)
            .field("variables", &self.environ.len())
            .field("reservation", &self.reservation)
            .field("profiles_sha256", &self.profiles_sha256)
            .finish()
    }
}

/// Why an episode's construction or run ended before its end. The state stands as the step that
/// failed left it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The controller's rejection: a link at a name the episode writes or removes, or, at the
    /// construction, a profile name the profiles file declares no profile under, or a profile or a
    /// hardware manifest the lane's close seconds cannot be read from.
    Rejected(Rejected),
    /// [`Error::Overflow`] or [`Error::OutOfRange`] from a bound or from the rounding of the phase
    /// bound. A conversion from [`Error`] gives a rejection as
    /// [`Stopped::Rejected`], never under this variant.
    Bound(Error),
    /// A step's failure.
    Failed(Failure),
}

impl fmt::Display for Stopped {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(rejected) => rejected.fmt(f),
            Self::Bound(error) => error.fmt(f),
            Self::Failed(failure) => failure.fmt(f),
        }
    }
}

impl std::error::Error for Stopped {}

impl From<Error> for Stopped {
    fn from(error: Error) -> Self {
        match error {
            Error::Rejected(rejected) => Self::Rejected(rejected),
            other => Self::Bound(other),
        }
    }
}

impl From<Failure> for Stopped {
    fn from(failure: Failure) -> Self {
        Self::Failed(failure)
    }
}

impl From<SystemError> for Stopped {
    fn from(error: SystemError) -> Self {
        Self::Failed(Failure::System(error))
    }
}

/// One episode's state, over the case type `C` of the seam its run takes. The run records the case,
/// its log, the launch identity, the creation's tag, the template, the start's reading on the
/// monotonic clock in nanoseconds and the experiment as it reaches each; [`Episode::deadlines`] holds
/// the run's deadline from the case's start.
pub struct Episode<'a, C> {
    pub(super) invocation: Invocation<'a>,
    pub(super) operator: &'a Operator,
    pub(super) profiles: &'a Value,
    pub(super) profile: &'a Value,
    pub(super) name: &'a Text,
    pub(super) lane_profile: Text,
    pub(super) lane_role: Text,
    /// Whether the profile's attachment mode is `multi-attach-one`.
    pub(super) multi_attach: bool,
    pub(super) section: Section,
    pub(super) observer: Observer,
    pub(super) receipt: PathBuf,
    pub(super) marks: Marks,
    pub(super) marker: Marker,
    pub(super) deadlines: Deadlines,
    pub(super) close_seconds: f64,
    pub(super) least: Value,
    pub(super) case: Option<C>,
    pub(super) case_log: Option<PathBuf>,
    pub(super) launch_identity: Option<Value>,
    pub(super) lost_creation: Option<Text>,
    pub(super) template_gone: bool,
    pub(super) template_id: Option<Text>,
    pub(super) requested_ns: Option<u64>,
    pub(super) experiment_id: Option<Text>,
    pub(super) terminal: bool,
    pub(super) restoration: Option<bool>,
    /// Whether [`Episode::run`] has been called.
    pub(super) ran: bool,
    pub(super) watched: bool,
    /// [`Episode::cleanup`] sets `cleaned` once it passes its entry checks, before its first clock
    /// read. Each public phase function calls `uncleaned` first and returns its refusal from then
    /// on, and cleanup's own steps call the `_unguarded` bodies.
    pub(super) cleaned: bool,
    pub(super) stop_requested: bool,
    pub(super) binding: Binding,
}

impl<'a, C> Episode<'a, C> {
    /// The state of the profile `name` of `manifest` before its run: the section with the profile's
    /// name, the episode, the profile's action and attachment, the contract's volumes and the three
    /// timeouts; the observer log of the role `fis` under the lane's profile; the receipt's path
    /// `<artifacts>/fis-<name>-<episode>.json`; the marks and the marker; the deadline rules of the
    /// poll and the call's seconds; the lane's close seconds; and the profiles file's least latency.
    /// A kernel timeout that cannot be read is null in the section.
    ///
    /// `manifest` is the profiles file [`check_manifest`](super::check_manifest) admitted: the
    /// profile, the production timeout and the least latency are read from that one document, which
    /// the target check reads too.
    ///
    /// # Errors
    ///
    /// [`Stopped::Rejected`] for a link at the observer log's path, then at the receipt's path;
    /// [`close_seconds`]'s errors, a rejection among them as [`Stopped::Rejected`];
    /// [`Stopped::Rejected`] for a name the file declares no profile under;
    /// [`Failure::Unreadable`] for a profiles file without a member the section, the
    /// lane or [`least_latency`] reads, or a kernel timeout that is no UTF-8; the system error of a
    /// link's check or of the resolve; [`Failure::Refused`] for seconds that [`Deadlines::new`]
    /// refuses.
    ///
    /// `new` returns [`Failure::Unreadable`] for a lane `profile` that is no string, after the two
    /// link checks and [`close_seconds`], which rejects a profile whose lane names no `role`. A
    /// lane `role` that [`close_seconds`] admits and that is no string leaves the episode's role
    /// empty. [`Episode::run`] returns [`Failure::Unreadable`] when it reads that `role` from the
    /// profile.
    pub fn new(
        files: &impl Files,
        invocation: Invocation<'a>,
        manifest: Manifest<'a>,
        name: &'a Text,
        operator: &'a Operator,
    ) -> Result<Self, Stopped> {
        let profiles = manifest.document();
        let profile = manifest.profile(name).map_err(Stopped::Rejected)?;
        let opening = Opening {
            profile: name.clone(),
            episode: Text::from_os(invocation.episode),
            action: field(profile, "action")?.clone(),
            attachment: field(profile, "attachment")?.clone(),
            targets: Value::Array(
                operator
                    .volumes()
                    .iter()
                    .map(|volume| Value::String(volume.clone()))
                    .collect(),
            ),
            test_timeout_io_us: field(profile, "timeout_io_us")?.clone(),
            production_timeout_io_us: field(profiles, "production_timeout_io_us")?.clone(),
            kernel_nvme_io_timeout: kernel_timeout(Path::new(NVME_IO_TIMEOUT))?,
        };
        let multi_attach =
            matches!(&opening.attachment, Value::String(mode) if *mode == ATTACHMENT_MODES[1]);
        let section = Section::new(opening);
        let named = field(field(profile, "lane")?, "profile")?;
        let unnamed = observer(invocation.observer, invocation.episode, Text::new());
        if let Some(log) = unnamed.path()
            && is_symlink(files, log)?
        {
            return Err(linked("the observer log ", log));
        }
        let mut stem = name.to_os().ok_or_else(|| {
            Failure::Unreadable(text!("the profile name ", name.repr(), " names no file"))
        })?;
        stem.push("-");
        stem.push(invocation.episode);
        let receipt = episode_file(invocation.artifacts.as_bytes(), &stem, ".json");
        if is_symlink(files, &receipt)? {
            return Err(linked("the receipt path ", &receipt));
        }
        let close_seconds = close_seconds(profile, invocation.hardware_manifest)?;
        let lane_profile = string(named, "profile")?;
        let observer = observer(
            invocation.observer,
            invocation.episode,
            lane_profile.clone(),
        );
        let lane_role = lane(profile, "role").unwrap_or_default();
        let least = least_latency(profiles)?;
        let marks = Marks::new(Path::new(invocation.artifacts), invocation.episode)?;
        let marker = Marker::new(
            invocation.custody,
            invocation.episode,
            lane_profile.clone(),
            lane_role.clone(),
            PathBuf::from(BOOT_ID),
        );
        let deadlines = Deadlines::new(invocation.poll, invocation.aws_seconds)?;
        Ok(Self {
            invocation,
            operator,
            profiles,
            profile,
            name,
            lane_profile,
            lane_role,
            multi_attach,
            section,
            observer,
            receipt,
            marks,
            marker,
            deadlines,
            close_seconds,
            least,
            case: None,
            case_log: None,
            launch_identity: None,
            lost_creation: None,
            template_gone: false,
            template_id: None,
            requested_ns: None,
            experiment_id: None,
            terminal: false,
            restoration: None,
            ran: false,
            watched: false,
            cleaned: false,
            stop_requested: false,
            binding: Binding::new(),
        })
    }

    pub fn section(&self) -> &Section {
        &self.section
    }

    pub fn receipt(&self) -> &Path {
        &self.receipt
    }

    pub fn deadlines(&self) -> &Deadlines {
        &self.deadlines
    }

    pub fn close_seconds(&self) -> f64 {
        self.close_seconds
    }

    pub fn case(&self) -> Option<&C> {
        self.case.as_ref()
    }

    pub fn case_mut(&mut self) -> Option<&mut C> {
        self.case.as_mut()
    }

    pub fn case_log(&self) -> Option<&Path> {
        self.case_log.as_deref()
    }

    pub fn launch_identity(&self) -> Option<&Value> {
        self.launch_identity.as_ref()
    }

    pub fn lost_creation(&self) -> Option<&Text> {
        self.lost_creation.as_ref()
    }

    pub fn template_id(&self) -> Option<&Text> {
        self.template_id.as_ref()
    }

    pub fn requested_ns(&self) -> Option<u64> {
        self.requested_ns
    }

    pub fn experiment_id(&self) -> Option<&Text> {
        self.experiment_id.as_ref()
    }

    /// What the custody marker reads of the episode's progress as it stands.
    pub fn progress(&self) -> Progress {
        Progress {
            experiment_id: self.experiment_id.clone(),
            terminal: self.terminal,
            lost_creation: self.lost_creation.clone(),
            template_gone: self.template_gone,
            requested: self.requested_ns.is_some(),
            restoration: self.restoration,
        }
    }
}

impl<C> Episode<'_, C> {
    /// Whether the episode observed its experiment's end.
    ///
    /// After cleanup's discovery, `terminal` is true once every listed experiment has ended, also
    /// where the listing never named the controller's own start.
    pub fn terminal(&self) -> bool {
        self.terminal
    }

    /// The restoration poll's result, once a poll completed behind the experiment's observed end;
    /// none before that, and none behind a poll that failed or was interrupted.
    ///
    /// After cleanup's discovery, the poll runs once every listed experiment has ended, also where
    /// the listing never named the controller's own start.
    pub fn restoration(&self) -> Option<bool> {
        self.restoration
    }

    /// The binding of the episode's experiment to its template, which every phase that reads the
    /// experiment shares.
    pub fn binding(&self) -> &Binding {
        &self.binding
    }
}

/// The member `key` of an object of the profiles file.
pub(super) fn field<'v>(value: &'v Value, key: &str) -> Result<&'v Value, Failure> {
    match value {
        Value::Object(fields) => fields.get(key),
        _ => None,
    }
    .ok_or_else(|| Failure::Unreadable(text!("the FIS profiles file holds no ", key)))
}

pub(super) fn lane(profile: &Value, key: &str) -> Result<Text, Failure> {
    string(field(field(profile, "lane")?, key)?, key)
}

fn string(value: &Value, key: &str) -> Result<Text, Failure> {
    match value {
        Value::String(name) => Ok(name.clone()),
        other => Err(Failure::Unreadable(text!(
            "the profile's lane ",
            key,
            " ",
            crate::python::repr(other),
            " is no string"
        ))),
    }
}

/// The controller's rejection of a link at `path`, which `what` names.
pub(super) fn linked(what: &str, path: &Path) -> Stopped {
    Stopped::Rejected(Rejected::new(text!(
        what,
        Text::from_os(path.as_os_str()),
        " is a symlink"
    )))
}

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::PathBuf;

use super::{Error, runs, target, text, usage};
use crate::exit::Supervisor;
use crate::record::HardwareClass;
use crate::store::{Store, View};

pub(super) const RUN_OPTIONS: &[&str] = &[
    "--state",
    "--profile",
    "--wall",
    "--grace",
    "--operator",
    "--fleet",
    "--manifest",
    "--fis-manifest",
    "--lane",
    "--fis",
    "--custody",
    "--cargo",
    "--platform",
];

pub(super) const REPEATED_OPTION: &str = "--environment";

pub(super) const DISPOSE_OPTIONS: &[&str] = &["--state", "--run", "--evidence"];

pub(super) fn exit(class: Option<HardwareClass>) -> Supervisor {
    match class {
        Some(HardwareClass::Completed) => Supervisor::Success,
        Some(HardwareClass::Held) => Supervisor::Held,
        _ => Supervisor::Verdict,
    }
}

pub fn run(args: &[OsString]) -> Supervisor {
    if usage::asked(args) {
        crate::output::line(usage::text());
        return Supervisor::Success;
    }
    match execute(args) {
        Ok((value, exit)) => {
            crate::output::line(&value);
            exit
        }
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "campaign hardware: {error}");
            error.exit()
        }
    }
}

pub(super) struct Args {
    pub values: BTreeMap<String, String>,
    pub environments: Vec<String>,
    pub ambient_roles: String,
}

impl Args {
    fn parse(command: &str, args: &[OsString]) -> Result<Self, Error> {
        let allowed = match command {
            "run" => RUN_OPTIONS,
            "dispose" => DISPOSE_OPTIONS,
            _ => return Err(Error::Rejected("expected run or dispose".into())),
        };
        if !args.len().is_multiple_of(2) {
            return Err(Error::Rejected("options require values".into()));
        }
        let mut parsed = Self {
            values: BTreeMap::new(),
            environments: Vec::new(),
            ambient_roles: if command == "run" {
                match std::env::var("KESTRIKE_HARDWARE_ROLES") {
                    Ok(value) => value,
                    Err(std::env::VarError::NotPresent) => String::new(),
                    Err(std::env::VarError::NotUnicode(_)) => {
                        return Err(Error::Rejected(
                            "KESTRIKE_HARDWARE_ROLES requires UTF-8".into(),
                        ));
                    }
                }
            } else {
                String::new()
            },
        };
        for pair in args.as_chunks::<2>().0 {
            let key = pair[0]
                .to_str()
                .ok_or_else(|| Error::Rejected("option requires ASCII".into()))?;
            let value = pair[1]
                .to_str()
                .filter(|v| !v.is_empty())
                .ok_or_else(|| Error::Rejected("option requires nonempty text".into()))?;
            text(value)?;
            if key == REPEATED_OPTION && command == "run" {
                parsed.environments.push(value.to_owned());
            } else if !allowed.contains(&key)
                || parsed
                    .values
                    .insert(key.to_owned(), value.to_owned())
                    .is_some()
            {
                return Err(Error::Rejected(format!("unknown or repeated {key}")));
            }
        }
        Ok(parsed)
    }
    pub fn required(&self, key: &str) -> Result<&str, Error> {
        self.values
            .get(key)
            .map(String::as_str)
            .ok_or_else(|| Error::Rejected(format!("missing {key}")))
    }
    pub fn get<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.values.get(key).map(String::as_str).unwrap_or(default)
    }
    pub fn path(&self, key: &str, default: &str) -> Result<PathBuf, Error> {
        crate::store::absolute_host(self.get(key, default).as_ref()).map_err(Error::from)
    }
}

/// Opens the hardware store of the state directory at `state` with a view
/// of that directory, making both when `initialize` is set.
///
/// The view holds the state directory whose marker this call read through
/// the view's handle. The store's locked directory is the entry `hardware`
/// beneath that handle: the directory this call made there, held from its
/// creation's checks on, or, for an entry that stood before the call, the
/// directory this call opened by that name. The store opens by its path
/// through [`Store::open_as`], which compares the locked directory's device
/// and inode with that directory's ahead of its first write, and a store that
/// marks an unmarked state directory opens the same way against the view's
/// root. Behind the store's lock the call requires that the view's path
/// still names the view's root and that the entry `hardware` beneath it is
/// still the store's directory; a move behind that check is outside it.
/// Without `initialize`, the entry's marker is read through the entry's
/// handle before the store opens. An entry `hardware` that exists before
/// the call keeps its mode and its default ACL.
///
/// # Errors
///
/// [`crate::store::Error::Replaced`] when the store's path names another
/// directory than the one this call made or opened beneath the checked
/// parent, or when an entry that stood at the creation is absent at the
/// open; [`Error::Rejected`] for a path
/// with a noncanonical component, a file-size limit below the marker's
/// length, or, without `initialize`, an absent hardware store; and each
/// error of the view's and the store's opens and of the marker reads.
fn hardware_store(state: &std::path::Path, initialize: bool) -> Result<(Store, View), Error> {
    let limit = crate::sys::controller_file_limit()?;
    let minimum = crate::store::MARKER_BYTES.len() as u64;
    if limit < minimum {
        return Err(Error::Rejected(format!(
            "hardware state requires a file-size hard limit of at least {minimum} bytes"
        )));
    }
    let bytes = state.as_os_str().as_encoded_bytes();
    if bytes
        .split(|byte| *byte == b'/')
        .skip(usize::from(state.is_absolute()))
        .any(|part| part.is_empty() || part == b"." || part == b"..")
    {
        return Err(Error::Rejected(
            "state path requires canonical components".into(),
        ));
    }
    crate::store::given_ancestors(state).map_err(Error::input_path)?;
    if initialize {
        crate::store::create_dirs(state)?;
    }
    let view = crate::store::View::open_no_symlinks(state)?;
    match view.require_state_marker() {
        Ok(()) => {}
        Err(crate::store::Error::Refused(crate::store::Refusal::Unmarked)) if initialize => {
            drop(Store::open_as(state, view.root().identity())?);
            view.require_state_marker()?;
        }
        Err(error) => return Err(error.into()),
    }
    let hardware = view.path().join("hardware");
    let made = if initialize {
        match crate::store::create_dir_beneath(view.root(), &super::name("hardware")) {
            Ok(made) => Some(made),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
            Err(error) => return Err(error.into()),
        }
    } else {
        None
    };
    let child = match made {
        Some(made) => made,
        None => match view.open_dir(view.root(), &super::name("hardware"))? {
            Some(child) => child,
            None if initialize => return Err(crate::store::Error::Replaced.into()),
            None => return Err(Error::Rejected("hardware run absent".into())),
        },
    };
    if !initialize {
        view.require_marker(&child)?;
    }
    let store = Store::open_as(&hardware, child.identity())?;
    let entry = view.open_dir(view.root(), &super::name("hardware"))?;
    if !view.current()? || entry.is_none_or(|entry| entry.identity() != child.identity()) {
        return Err(crate::store::Error::Replaced.into());
    }
    Ok((store, view))
}

fn execute(args: &[OsString]) -> Result<(serde_json::Value, Supervisor), Error> {
    let (command, rest) = args
        .split_first()
        .ok_or_else(|| Error::Rejected("expected hardware action".into()))?;
    let command = command.to_str().unwrap_or("");
    let args = Args::parse(command, rest)?;
    let state = PathBuf::from(args.required("--state")?);
    if command == "dispose" {
        let number = args
            .required("--run")?
            .parse::<u64>()
            .map_err(|_| Error::Rejected("run requires an integer".into()))?;
        if number == 0 {
            return Err(Error::Rejected("run requires a positive integer".into()));
        }
        let disposition =
            crate::record::HardwareDisposition::new(number, text(args.required("--evidence")?)?)
                .ok_or_else(|| {
                    Error::Rejected("a disposition requires nonblank evidence".into())
                })?;
        let (store, _) = hardware_store(&state, false)?;
        runs::reconcile(&store)?;
        let creation = runs::dispose(&store, disposition)?;
        return Ok((
            serde_json::json!({"run": number, "disposed": true, "recorded": creation == crate::store::Creation::Created}),
            Supervisor::Success,
        ));
    }
    let (store, parent) = hardware_store(&state, true)?;
    runs::admit(&store)?;
    runs::campaign_headroom(&parent)?;
    let target = target::Target::parse(&args)?;
    let record = super::controller::run(&store, target)?;
    let exit = exit(record.class);
    Ok((serde_json::json!(record), exit))
}

#[cfg(test)]
#[path = "cli_tests.rs"]
mod tests;

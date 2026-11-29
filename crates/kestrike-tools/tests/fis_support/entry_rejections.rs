use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;

use kestrike_tools::json;

use super::Inputs;
use super::entered::table_args;
use super::process::Fixture;

pub(crate) struct EntryRow {
    pub(crate) case: &'static str,
    pub(crate) line: u32,
    pub(crate) arrange: fn(&Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>),
    pub(crate) out: &'static str,
    pub(crate) entry: Option<&'static str>,
}

fn base(fixture: &Fixture) -> Vec<OsString> {
    table_args(fixture, &Inputs::base())
}

fn replaced(mut args: Vec<OsString>, flag: &str, given: OsString) -> Vec<OsString> {
    let at = args.iter().position(|arg| arg == flag).expect("the words name the flag");
    args[at + 1] = given;
    args
}

fn campaign(fixture: &Fixture, profiles: &str, budget: &str) -> Vec<OsString> {
    let mut args = replaced(base(fixture), "--profile", OsString::from(profiles));
    args[0] = OsString::from("campaign");
    let at = args.iter().position(|arg| arg == "--profile").expect("the words name --profile");
    args[at] = OsString::from("--profiles");
    args.extend([OsString::from("--budget-seconds"), OsString::from(budget)]);
    args
}

fn torn(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    let torn = fixture.at("torn.json");
    fs::write(&torn, r#"{"version": 1, "platforms": "#).expect("the manifest is written");
    let args = replaced(base(fixture), "--hardware-manifest", torn.into_os_string());
    (args, fixture.environ(&[]))
}

fn missing(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    let args = replaced(
        base(fixture),
        "--hardware-manifest",
        fixture.at("missing.json").into_os_string(),
    );
    (args, fixture.environ(&[]))
}

fn unnamed(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    (base(fixture), fixture.environ(&[("KESTRIKE_HARDWARE_PLATFORM", None)]))
}

fn unknown_row(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    let row = Some(OsString::from("no-such-row"));
    (base(fixture), fixture.environ(&[("KESTRIKE_HARDWARE_PLATFORM", row)]))
}

fn custody_file(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    let custody = fixture.at("custody-file");
    fs::write(&custody, "").expect("the file is written");
    let args = replaced(base(fixture), "--custody", custody.into_os_string());
    (args, fixture.environ(&[]))
}

fn custody_read_only(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    let custody = fixture.at("custody-read-only");
    fs::create_dir(&custody).expect("the directory is made");
    fs::set_permissions(&custody, fs::Permissions::from_mode(0o500)).expect("the mode is set");
    let args = replaced(base(fixture), "--custody", custody.into_os_string());
    (args, fixture.environ(&[]))
}

fn no_profile(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    let args = replaced(base(fixture), "--profile", OsString::from("fis-nope"));
    (args, fixture.environ(&[]))
}

fn undeclared(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    (campaign(fixture, "fis-read-latency fis-paus", "11000"), fixture.environ(&[]))
}

fn none_chosen(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    (campaign(fixture, "", "11000"), fixture.environ(&[]))
}

fn past_budget(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    (campaign(fixture, "fis-read-latency fis-pause", "100"), fixture.environ(&[]))
}

fn linked(fixture: &Fixture, directory: &str, name: &str) {
    let target = fixture.at("elsewhere");
    fs::write(&target, "kept\n").expect("the target is written");
    let _ = fs::create_dir(fixture.at(directory));
    std::os::unix::fs::symlink(&target, fixture.at(directory).join(name)).expect("the link");
}

fn observer_link(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    linked(fixture, "observer", "e1.jsonl");
    (base(fixture), fixture.environ(&[]))
}

fn receipt_link(fixture: &Fixture) -> (Vec<OsString>, Vec<(OsString, OsString)>) {
    linked(fixture, "artifacts", "fis-fis-read-latency-e1.json");
    (base(fixture), fixture.environ(&[]))
}

pub(crate) const ENTRY_REJECTIONS: [EntryRow; 11] = [
    EntryRow {
        case: "a torn hardware manifest",
        line: 1839,
        arrange: torn,
        out: "rejected input: Rejected: the hardware manifest <d>/torn.json is unusable: malformed hardware manifest: JSONDecodeError: Expecting value: line 1 column 29 (char 28)\n",
        entry: Some("rejected input: Rejected: the hardware manifest <d>/torn.json is unusable: malformed hardware manifest: the bytes are no JSON document: expected a value at byte 28\n"),
    },
    EntryRow {
        case: "a missing hardware manifest",
        line: 1839,
        arrange: missing,
        out: "rejected input: Rejected: the hardware manifest <d>/missing.json is unusable: [Errno 2] No such file or directory: '<d>/missing.json'\n",
        entry: None,
    },
    EntryRow {
        case: "no platform row named",
        line: 1841,
        arrange: unnamed,
        out: "rejected input: Rejected: no platform row named; name the host's row with KESTRIKE_HARDWARE_PLATFORM\n",
        entry: None,
    },
    EntryRow {
        case: "a platform row the manifest lacks",
        line: 1841,
        arrange: unknown_row,
        out: "rejected input: Rejected: no platform row 'no-such-row'; name the host's row with KESTRIKE_HARDWARE_PLATFORM\n",
        entry: None,
    },
    EntryRow {
        case: "a custody path that is a file",
        line: 1848,
        arrange: custody_file,
        out: "rejected input: Rejected: the custody directory <d>/custody-file is unusable: [Errno 20] Not a directory: '<d>/custody-file'\n",
        entry: None,
    },
    EntryRow {
        case: "a custody directory of mode 0500",
        line: 1850,
        arrange: custody_read_only,
        out: "rejected input: Rejected: the custody directory <d>/custody-read-only is not writable by this account, so a held group or an unconfirmed fault could leave no marker\n",
        entry: None,
    },
    EntryRow {
        case: "an episode's profile the file declares not",
        line: 1870,
        arrange: no_profile,
        out: "rejected input: Rejected: no FIS profile 'fis-nope'\n",
        entry: None,
    },
    EntryRow {
        case: "a campaign naming an undeclared profile",
        line: 1878,
        arrange: undeclared,
        out: "rejected input: Rejected: KESTRIKE_FIS_PROFILES names undeclared profiles ['fis-paus']\n",
        entry: None,
    },
    EntryRow {
        case: "a campaign naming no profile",
        line: 1881,
        arrange: none_chosen,
        out: "rejected input: Rejected: KESTRIKE_FIS_PROFILES names no profile, so the contract would qualify nothing; name the provisioned profiles\n",
        entry: None,
    },
    EntryRow {
        case: "a campaign past its budget",
        line: 1888,
        arrange: past_budget,
        out: "rejected input: Rejected: the chosen profiles need up to 5638 s, past the 100 s budget\n",
        entry: None,
    },
    EntryRow {
        case: "a link at the observer log's name",
        line: 379,
        arrange: observer_link,
        out: "rejected input: Rejected: the observer log <d>/observer/e1.jsonl is a symlink\n",
        entry: None,
    },
];

pub(crate) const RECEIPT_LINK: EntryRow =
    EntryRow {
        case: "a link at the receipt's name",
        line: 384,
        arrange: receipt_link,
        out: "rejected input: Rejected: the receipt path <d>/artifacts/fis-fis-read-latency-e1.json is a symlink\n",
        entry: None,
    };

pub(crate) fn rows() -> Vec<&'static EntryRow> {
    ENTRY_REJECTIONS.iter().chain(std::iter::once(&RECEIPT_LINK)).collect()
}

pub(crate) fn unlocked(fixture: &Fixture) {
    let custody = fixture.at("custody-read-only");
    if custody.exists() {
        fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("the mode is set");
    }
    let _ = json::line;
}

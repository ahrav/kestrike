//! The check of a hardware manifest and its reader.

use std::ffi::OsString;
use std::fs::File;
use std::io::{self, Read};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use super::constants::{
    CASE_KEYS, CHANNEL, DISPOSITIONS, ENVELOPE_FIELDS, OPTIONAL_PROFILE_KEYS, PROFILE_KEYS,
    ROLE_KEYS, UNREAD, identity_lines, is_device_identity, is_environment_name, is_episode_name,
};
use super::error::{Error, need};
use super::record::PATH_INPUTS;
use super::shape::{
    self, Fault, Item, compare, contains, count, distinct, equals, get, index_by, is_integer,
    items, keys, limit, members, object,
};
use crate::fixtures::close;
use crate::json::{self, Object, Value};
use crate::paths;
use crate::python::{hexdigest, repr, str_of, truthy};
use crate::text::{Text, text};

const UTF8_MARK: &[u8] = b"\xef\xbb\xbf";

/// `read_manifest` reads the file at `path` once, decodes it as JSON, checks the whole document with
/// [`check_manifest`] and returns its platform rows in document order. It opens `path` as a pure POSIX path,
/// with empty and `.` components dropped and an empty path read as `.`, so `profiles.json/` names the file
/// `profiles.json`. The caller must supply a trusted manifest that fits in memory: the read takes the whole
/// file.
///
/// # Errors
///
/// [`Error::System`] with the open error if opening fails, the close error if closing fails, or the read error
/// if reading fails and closing succeeds, and [`Error::Refused`] after `malformed hardware manifest: ` for
/// invalid UTF-8 or malformed JSON, for a document the JSON reader refuses at its limits (nesting past
/// [`json::MAX_DEPTH`] levels, an integer of more than [`json::MAX_INTEGER_DIGITS`] digits), and for a
/// failed check.
pub fn read_manifest(path: &Path) -> Result<Object, Error> {
    read_manifest_closing(path, close)
}

/// [`read_manifest`] with `close` as the file's close, which takes the file once the read has ended.
fn read_manifest_closing(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<Object, Error> {
    let (mut top, _) = read_checked(path, close)?;
    match top.remove("platforms") {
        Some(Value::Object(platforms)) => Ok(platforms),
        _ => unreachable!("a checked manifest's platforms are an object"),
    }
}

/// `read_checked` reads the file at `path` as [`read_manifest`] does and returns the whole document that
/// [`check_manifest`] accepted beside the SHA-256 of every byte of that one read, as 64 lowercase
/// hexadecimal digits. `close` takes the file once the read has ended.
///
/// # Errors
///
/// The errors of [`read_manifest`].
pub(crate) fn read_checked(
    path: &Path,
    close: impl FnOnce(File) -> io::Result<()>,
) -> Result<(Object, Text), Error> {
    let bytes = read_whole(path, close).map_err(Error::System)?;
    let document = decode(&bytes)?;
    check_manifest(&document)?;
    match document {
        Value::Object(top) => Ok((top, Text::from(hexdigest(&bytes)))),
        _ => unreachable!("a checked manifest is an object"),
    }
}

/// `read_whole` opens `path` as a pure POSIX path and reads the file to its end through
/// [`read_open`].
fn read_whole(path: &Path, close: impl FnOnce(File) -> io::Result<()>) -> io::Result<Vec<u8>> {
    let spelled = OsString::from_vec(paths::pure_os(path.as_os_str().as_bytes()));
    read_open(File::open(spelled)?, usize::MAX, close)
}

/// `read_open` reads `file` through a read that stops one byte past `most`, so it returns more
/// than `most` bytes only for a file that holds more. `close` takes the file once the read has
/// ended; its error stands ahead of the read's.
pub(super) fn read_open(
    file: File,
    most: usize,
    close: impl FnOnce(File) -> io::Result<()>,
) -> io::Result<Vec<u8>> {
    let past = u64::try_from(most).unwrap_or(u64::MAX).saturating_add(1);
    let mut bytes = Vec::new();
    let read = (&file).take(past).read_to_end(&mut bytes);
    close(file)?;
    read?;
    Ok(bytes)
}

/// `decode` drops one leading UTF-8 byte order mark and reads the rest as strict UTF-8 holding one JSON
/// document: objects keep their members in document order, a repeated key keeps its last value, and
/// `NaN`, `Infinity` and `-Infinity` are floats.
fn decode(bytes: &[u8]) -> Result<Value, Error> {
    let skipped = if bytes.starts_with(UTF8_MARK) {
        UTF8_MARK.len()
    } else {
        0
    };
    let text = std::str::from_utf8(&bytes[skipped..]).map_err(|error| {
        Error::malformed(&text!(
            "the bytes are not UTF-8 from byte ",
            skipped + error.valid_up_to()
        ))
    })?;
    json::parse(text).map_err(|error| {
        Error::malformed(&text!(
            "the bytes are no JSON document: ",
            error.reason(),
            " at byte ",
            skipped + error.offset()
        ))
    })
}

/// The refusal at a point where the item `at` holds a value of a kind the check cannot read.
fn shaped(at: &Text, fault: &Fault) -> Error {
    Error::malformed(&text!(at, ": ", fault.to_string()))
}

/// The value of a key the check has found in `object`.
///
/// # Panics
///
/// `member` panics when the key is absent; each caller reads a key that a passed check of the object's keys
/// requires.
fn member<'a>(object: &'a Object, key: &str) -> &'a Value {
    object
        .get(key)
        .unwrap_or_else(|| panic!("the key check found the key {key}"))
}

/// The repr of a Python list or tuple of texts, between `open` and `close`.
fn list_repr<'a>(items: impl IntoIterator<Item = &'a Text>, open: char, close: char) -> Text {
    let items: Vec<String> = items.into_iter().map(Text::repr).collect();
    text!(open.to_string(), items.join(", "), close.to_string())
}

fn texts(names: &[&str]) -> Vec<Text> {
    names.iter().map(|name| Text::from(*name)).collect()
}

/// `check_manifest` makes the checks of a hardware manifest in order and returns its platform rows.
/// `document` must satisfy the JSON reader's nesting limit of [`json::MAX_DEPTH`] levels.
///
/// # Errors
///
/// [`Error::Refused`] after `malformed hardware manifest: `, naming the first check that fails, or the
/// first point where a value's kind is one the check cannot read, with a statement of that shape.
pub fn check_manifest(document: &Value) -> Result<&Object, Error> {
    let refused = || Error::malformed(&Text::from("top-level keys"));
    let Value::Object(top) = document else {
        return Err(refused());
    };
    let optional_object = |key: &str| {
        top.get(key)
            .is_none_or(|value| matches!(value, Value::Object(_)))
    };
    let names = keys(top);
    let keyed = names.holds_all(&["version", "platforms", "profiles"])
        && names.within(&[
            "version",
            "platforms",
            "profiles",
            "qualification",
            "packages",
        ])
        && optional_object("qualification")
        && optional_object("packages");
    if !keyed {
        return Err(refused());
    }
    let version = member(top, "version");
    need(equals(version, 1), || text!("version ", repr(version)))?;
    let (Value::Object(platforms), Value::Object(profiles)) =
        (member(top, "platforms"), member(top, "profiles"))
    else {
        return Err(Error::malformed(&Text::from(
            "platforms and profiles must be objects",
        )));
    };
    for (name, row) in platforms.iter() {
        check_platform(name, row)?;
    }
    let mut killer = None;
    for (name, profile) in profiles.iter() {
        killer = check_profile(name, profile, platforms, killer)?;
    }
    Ok(platforms)
}

/// The checks of one platform row, in order.
fn check_platform(name: &Text, row: &Value) -> Result<(), Error> {
    need(is_episode_name(name), || {
        text!(
            "platform name ",
            name.repr(),
            " is not an episode name of letters, digits, '.', '_' and '-' starting with a letter or \
             digit, which a CI episode needs"
        )
    })?;
    let at = text!("platform ", name);
    let keys = members(row).map_err(|fault| shaped(&at, &fault))?;
    need(
        keys.holds_all(&["machine", "supported", "owner"])
            && keys.within(&["machine", "supported", "owner", "envelope"]),
        || at.clone(),
    )?;
    let row = object(row).map_err(|fault| shaped(&at, &fault))?;
    let Value::Bool(supported) = *member(row, "supported") else {
        return Err(Error::malformed(&at));
    };
    let machine = member(row, "machine");
    let lines = match machine {
        Value::String(machine) => identity_lines(machine),
        _ => &[],
    };
    need(!lines.is_empty(), || {
        text!(
            "platform ",
            name,
            " names machine ",
            repr(machine),
            ", which has no CPU identity lines"
        )
    })?;
    let no_envelope = Object::new();
    let envelope = match row.get("envelope") {
        None => &no_envelope,
        Some(Value::Object(envelope))
            if envelope
                .iter()
                .all(|(key, _)| ENVELOPE_FIELDS.iter().any(|field| key == field)) =>
        {
            envelope
        }
        Some(_) => return Err(Error::malformed(&text!("platform ", name, " envelope"))),
    };
    let short: Vec<Text> = ENVELOPE_FIELDS
        .iter()
        .filter(|field| {
            let value = envelope.get(field);
            empty(value) || !shaped_field(field, value, lines)
        })
        .map(|field| Text::from(*field))
        .collect();
    need(!supported || short.is_empty(), || {
        text!(
            "platform ",
            name,
            " is supported with an envelope short of ",
            list_repr(&short, '[', ']')
        )
    })
}

/// Whether an envelope's field is `in (None, "", [], {}, "unreadable")`, an absent field included.
fn empty(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.is_empty() || UNREAD.iter().any(|unread| text == unread),
        Some(Value::Array(items)) => items.is_empty(),
        Some(Value::Object(object)) => object.is_empty(),
        Some(_) => false,
    }
}

/// Whether an envelope's `devices`, `cpu_family` or `cpu_features` has its shape: PCI identities, the
/// machine's identity lines with stripped, read values, and features of one word each. Every other field
/// has its shape.
fn shaped_field(field: &str, value: Option<&Value>, lines: &[&str]) -> bool {
    match (field, value) {
        ("devices", Some(Value::Object(devices))) => devices.iter().all(
            |(_, identity)| matches!(identity, Value::String(identity) if is_device_identity(identity)),
        ),
        ("cpu_family", Some(Value::Object(family))) => {
            family.len() == lines.len()
                && family
                    .iter()
                    .all(|(key, _)| lines.iter().any(|line| key == line))
                && family.iter().all(|(_, value)| match value {
                    Value::String(value) => {
                        !value.is_empty()
                            && *value == value.strip()
                            && !UNREAD.iter().any(|unread| value == unread)
                    }
                    _ => false,
                })
        }
        ("cpu_features", Some(Value::Array(features))) => {
            features.iter().all(|feature| match feature {
                Value::String(feature) => {
                    !feature.is_empty() && feature.split() == [feature.clone()]
                }
                _ => false,
            })
        }
        ("devices" | "cpu_family" | "cpu_features", _) => false,
        _ => true,
    }
}

/// The checks of one profile, its roles and their cases; it returns the profile's name when one of its
/// roles is killed.
fn check_profile<'a>(
    name: &'a Text,
    profile: &Value,
    platforms: &Object,
    killer: Option<&Text>,
) -> Result<Option<&'a Text>, Error> {
    let at = text!("profile ", name);
    let keys = members(profile).map_err(|fault| shaped(&at, &fault))?;
    let optional: Vec<&str> = PROFILE_KEYS
        .iter()
        .chain(&OPTIONAL_PROFILE_KEYS)
        .copied()
        .collect();
    need(
        keys.holds_all(&PROFILE_KEYS) && keys.within(&optional),
        || at.clone(),
    )?;
    let profile = object(profile).map_err(|fault| shaped(&at, &fault))?;
    let disposed = match member(profile, "platforms") {
        Value::Object(rows) => {
            rows.len() == platforms.len()
                && rows
                    .iter()
                    .all(|(row, _)| platforms.get_text(row).is_some())
                && rows.iter().all(|(_, disposition)| {
                    matches!(disposition, Value::String(disposition)
                        if DISPOSITIONS.iter().any(|known| disposition == known))
                })
        }
        _ => false,
    };
    need(disposed, || {
        text!(
            "profile ",
            name,
            " needs one disposition of ",
            list_repr(&texts(&DISPOSITIONS), '(', ')'),
            " per platform row"
        )
    })?;
    if let Some(killer) = killer {
        return Err(Error::malformed(&text!(
            "profile ",
            name,
            " follows the kill profile ",
            killer,
            ", whose host awaits containment"
        )));
    }
    let roles = object(member(profile, "roles"))
        .map_err(|fault| shaped(&text!("profile ", name, " roles"), &fault))?;
    let kills = kills_a_role(name, roles)?;
    need(equals(member(profile, "retries"), 0), || {
        text!("profile ", name, " declares retries")
    })?;
    need(!roles.is_empty(), || {
        text!("profile ", name, " has no roles")
    })?;
    need(conjunction(profile, roles), || {
        text!("profile ", name, " conjunction")
    })?;
    let evidence = profile.get("evidence").is_none_or(|evidence| {
        matches!(evidence, Value::String(evidence) if evidence.starts_with(&Text::from("KESTRIKE_")))
    });
    need(evidence, || text!("profile ", name, " evidence"))?;
    need(profile.get("evidence").is_some() || !kills, || {
        text!("profile ", name, " kills a role without an evidence gate")
    })?;
    // The kill marker's name holds the episode alone, which the roles of a sweep share, so two kill
    // roles of one profile would write one file.
    let killers: Vec<&Text> = roles
        .iter()
        .filter(|(_, role)| contains(role, "kill").unwrap_or(false))
        .map(|(role_name, _)| role_name)
        .collect();
    need(killers.len() <= 1, || {
        text!(
            "profile ",
            name,
            " kills the roles ",
            list_repr(killers.iter().copied(), '[', ']'),
            ", which would share the episode's one kill marker"
        )
    })?;
    let mut clients: Vec<&Text> = Vec::new();
    for (role_name, role) in roles.iter() {
        clients.extend(check_role(name, role_name, role, roles)?);
    }
    let count = clients.len();
    clients.sort_unstable();
    clients.dedup();
    need(clients.len() == count, || {
        text!("profile ", name, " declares one client index for two roles")
    })?;
    Ok(kills.then_some(name))
}

/// Whether `"kill" in role` holds for a role, read in order up to the first that holds.
fn kills_a_role(name: &Text, roles: &Object) -> Result<bool, Error> {
    for (role_name, role) in roles.iter() {
        if contains(role, "kill")
            .map_err(|fault| shaped(&text!("role ", name, "/", role_name), &fault))?
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `conjunction` accepts an omitted field or an array of non-empty chains. Each entry is a string whose
/// first `:` separates a key in `roles` from a non-empty case name.
fn conjunction(profile: &Object, roles: &Object) -> bool {
    let Some(chains) = profile.get("conjunction") else {
        return true;
    };
    let Value::Array(chains) = chains else {
        return false;
    };
    chains.iter().all(|chain| match chain {
        Value::Array(entries) if !entries.is_empty() => entries.iter().all(|entry| match entry {
            Value::String(entry) => {
                let bytes = entry.as_bytes();
                let (role, case) = match bytes.iter().position(|&byte| byte == b':') {
                    Some(at) => (&bytes[..at], &bytes[at + 1..]),
                    None => (bytes, &bytes[bytes.len()..]),
                };
                roles.iter().any(|(key, _)| key.as_bytes() == role) && !case.is_empty()
            }
            _ => false,
        }),
        _ => false,
    })
}

/// The cases a role may declare `kill` over, each with the sentence, from a person's read of the
/// case's source, of what its process parks through behind a stop that is not shown.
/// [`check_role`] refuses a role with `kill` over a case that no row names. A role it admits has
/// a case of a row's exact name: admission proves no notice in the case's output and nothing of
/// the memory a device may write.
///
/// At a role's kill point the lane reads the case's output once for a custody notice, a line
/// that ends with the words of `NOTICE_END` of
/// `crates/kestrike-tools/src/hardware_run/supervise.rs`. Where both streams gave their text and
/// neither holds one, the role passes that read, and the lane withholds the kill otherwise. A
/// role that passes is not yet killed: the kill goes out only behind the kill marker's write,
/// with no lane signal recorded and to a group with a live member. A park through `hold` or
/// `hold_once` of `crates/kestrike/src/storage/device/spdk/connect.rs` attempts the notice and
/// parks whatever becomes of the attempt, and a park through neither writes no such line, so a
/// case that parks through neither passes the read while a device may still write the memory its
/// process holds. A row therefore stands only for a case whose every park behind a stop that is
/// not shown goes, by a person's read of its source, through one of the two.
///
/// The table holds that one kind of park. Two more kinds have no row and no condition here, so
/// a case of either is refused as every case without a row is: a wait that asks for the kill
/// and must write no notice, which is safe only where an IOMMU bounds the device, and a device
/// holder outside the case's process group, whose lines the lane does not read. The change that
/// moves a profile with such a case adds its kind of park to the check with the condition that
/// makes the kill safe.
///
/// The check compares a case's name with the rows' names and reads no sentence: a sentence is a
/// person's reading of the case's source. The case
/// `the_row_of_a_kill_role_s_case_stands_on_a_reading_of_the_case_s_source` of `manifest_tests.rs`
/// holds each row to names and lines of that source, as it stands in the checkout this crate is
/// built from, and fails for a row it has no reading for. A `run` that builds the case from
/// another root runs a source that neither the sentence nor that case read.
const KILL_PARKS: [(&str, &str); 1] = [(
    "net::host_pair_tests::the_owner_serves_the_volume",
    "every wait for good of its process behind a stop that is not shown is the park of its \
     runner, `stopped_or_held` of `crates/kestrike/src/net/ena_hardware_tests.rs`, through \
     `hold`: the case starts under that runner through `served`, and the supervisor it hands the \
     start, `Unexpected`, panics where it is asked to contain, so a request to contain parks no \
     thread and each end of the start comes to the runner's reading of the stops",
)];

/// `check_role` validates the role and its cases in order and returns `env.KESTRIKE_CLIENT` if present.
/// Its last check holds a role that declares `kill` to [`KILL_PARKS`]: behind the checks of the
/// role's one case, it refuses the role where no row names that case.
fn check_role<'a>(
    name: &Text,
    role_name: &Text,
    entry: &'a Value,
    roles: &'a Object,
) -> Result<Option<&'a Text>, Error> {
    let at = text!("role ", name, "/", role_name);
    let fault = |fault: Fault| shaped(&at, &fault);
    need(members(entry).map_err(fault)?.within(&ROLE_KEYS), || {
        at.clone()
    })?;
    let role = object(entry).map_err(fault)?;
    need(role.get("cases").is_some_and(truthy), || at.clone())?;
    let env = match role.get("env") {
        None => None,
        Some(Value::Object(env))
            if env.iter().all(|(key, value)| {
                is_environment_name(key) && matches!(value, Value::String(_))
            }) =>
        {
            Some(env)
        }
        Some(_) => return Err(Error::malformed(&text!(at, " env"))),
    };
    let unknown = || Error::malformed(&text!(at, " waits on an unknown role"));
    let predecessor = match role.get("after") {
        None | Some(Value::Null) => None,
        Some(Value::String(after)) => Some((after, roles.get_text(after).ok_or_else(unknown)?)),
        Some(_) => return Err(unknown()),
    };
    if let Some((after, predecessor)) = predecessor {
        let ready = get(predecessor, "ready")
            .map_err(|fault| shaped(&text!("role ", name, "/", after), &fault))?;
        need(
            matches!(ready, Some(Value::String(ready)) if !ready.is_empty()),
            || {
                text!(
                    at,
                    " waits on ",
                    after,
                    ", which declares no readiness line"
                )
            },
        )?;
    }
    let depth = predecessors(name, roles, role_name, entry, |_| {})?;
    need(depth.is_some(), || text!(at, " waits on itself"))?;
    let lines = ["ready", "closing"].iter().all(|key| match role.get(key) {
        None => true,
        Some(Value::String(line)) => !line.is_empty(),
        Some(_) => false,
    });
    need(lines, || {
        text!(at, " readiness and closing lines are non-empty strings")
    })?;
    let cases = member(role, "cases");
    let ready = role.get("ready").is_some_and(truthy);
    let closes = ready && role.get("closing").is_some_and(truthy)
        || !closes_on_sigterm(cases).map_err(fault)?;
    need(closes, || {
        text!(
            at,
            " closes on SIGTERM without a readiness and a closing line"
        )
    })?;
    let killed = role.get("kill");
    let delay = match killed {
        None => true,
        Some(kill) => limit(kill, false).map_err(fault)? && ready,
    };
    need(delay, || text!(at, " kill"))?;
    need(
        killed.is_none() || count(cases).map_err(fault)? == 1,
        || text!(at, " kill role runs one case"),
    )?;
    let read = items(cases)
        .map_err(fault)?
        .map(Item::object)
        .collect::<Result<Vec<_>, _>>()
        .map_err(fault)?;
    let ids = read.iter().map(|case| case.get("id"));
    need(distinct(ids).map_err(fault)? == read.len(), || {
        text!(at, " names a case twice")
    })?;
    for case in &read {
        check_case(case, env)?;
    }
    if let (Some(_), [case]) = (killed, read.as_slice()) {
        let id = member(case, "id");
        let named = matches!(id, Value::String(id)
            if KILL_PARKS.iter().any(|(case, _)| id == case));
        need(named, || {
            text!(
                at,
                " declares kill over the case ",
                str_of(id),
                ", which no row of KILL_PARKS of crates/kestrike-tools/src/hardware_lane/manifest.rs \
                 names: a row needs the case's full name and one sentence, from a read of the \
                 case's source, that says through what its process parks behind a stop that is \
                 not shown, and a row stands only for a case whose every such park goes through \
                 hold or hold_once of crates/kestrike/src/storage/device/spdk/connect.rs, which \
                 write the custody notice the kill point reads; a case that parks otherwise is \
                 admitted by no row, and the change that moves its profile adds its kind of park \
                 to this check with the condition that makes its kill safe"
            )
        })?;
    }
    Ok(env
        .and_then(|env| env.get("KESTRIKE_CLIENT"))
        .map(|client| match client {
            Value::String(client) => client,
            _ => unreachable!("the env check admits string values alone"),
        }))
}

/// Whether a case's `closes_on_sigterm` is true, read in order up to the first that is.
fn closes_on_sigterm(cases: &Value) -> Result<bool, Fault> {
    for case in items(cases)? {
        if case.object()?.get("closes_on_sigterm").is_some_and(truthy) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Start with `role`, the entry for `name`. Each successful `after` lookup visits the predecessor
/// in chain order. `Some(n)` counts the predecessors; a cycle returns `None` after `roles.len()` visits.
///
/// # Errors
/// A failed lookup or field read names the profile and current role. Earlier visits have already run.
pub(crate) fn predecessors<'a>(
    profile: &Text,
    roles: &'a Object,
    mut name: &'a Text,
    mut role: &'a Value,
    mut visit: impl FnMut(&Value),
) -> Result<Option<usize>, Error> {
    let mut depth = 0;
    loop {
        let failed = |fault| shaped(&text!("role ", profile, "/", name), &fault);
        let after = shape::get(role, "after").map_err(failed)?;
        let Some(after) = after.filter(|after| **after != Value::Null) else {
            return Ok(Some(depth));
        };
        depth += 1;
        if depth > roles.len() {
            return Ok(None);
        }
        (name, role) = index_by(roles, after).map_err(failed)?;
        visit(role);
    }
}

/// The variables the lane sets in a case's environment and takes as no input, in the order the check
/// refuses them: the episode's name, and the SHA-256 the lane recorded of the case's mappings file
/// ahead of the case.
const LANE_SET: [&str; 2] = ["KESTRIKE_EPISODE", "KESTRIKE_RECORD_SHA256"];

/// The checks of one case, in order; `env` is its role's `env`, where the role holds one.
///
/// A case's `inputs` and its role's `env` name no variable of [`LANE_SET`]: the lane sets each of
/// them in the case's environment itself and takes none of them as an input.
///
/// The check of the two selectors counts the names of [`PATH_INPUTS`] among the case's `inputs` and
/// the keys of `env`, the names the lane gives the case. The lane and the judge take a case's
/// mappings file from `KESTRIKE_MAPPINGS` ahead of `KESTRIKE_RELEASE_STATE_DIR`, while a case that
/// releases its binding reads the state directory's file, so a case that can receive both names has
/// two selectors of one file and is refused, whatever the values and also where both name one file.
///
/// The last check reads `env` for the names of [`CHANNEL`]. A case's `inputs` are the one place
/// that names its containment channel: for a case that names it there the lane requires a
/// containment controller, makes the channel and sets both names to the paths it made, and the
/// judge asks an acknowledged exchange of that case. The lane gives a case the names of `env` as
/// well, so a name of the channel there would hand a case that names no channel among its `inputs`
/// a channel path the lane did not make, with no controller required and no exchange judged. A
/// case whose role's `env` holds one is refused, also where the case names the channel among its
/// `inputs`: the refusal says that the `env` gives the case the name and that a case names its
/// channel among its `inputs` alone.
fn check_case(case: &Object, env: Option<&Object>) -> Result<(), Error> {
    let names = keys(case);
    need(
        names.holds_all(&CASE_KEYS) && names.within(&CASE_KEYS),
        || {
            let mut sorted: Vec<&Text> = case.iter().map(|(key, _)| key).collect();
            sorted.sort();
            text!(
                "case ",
                repr(case.get("id").unwrap_or(&Value::Null)),
                " keys ",
                list_repr(sorted, '[', ']')
            )
        },
    )?;
    let at = text!("case ", str_of(member(case, "id")));
    let fault = |fault: Fault| shaped(&at, &fault);
    let expected = member(case, "expected");
    need(
        is_integer(expected) && compare(expected, 1).is_some_and(|order| order.is_ge()),
        || text!(at, " expects no test"),
    )?;
    let limits = limit(member(case, "deadline"), true).map_err(fault)?
        && limit(member(case, "grace"), true).map_err(fault)?;
    need(limits, || {
        text!(at, " needs a finite positive deadline and grace")
    })?;
    let inputs = member(case, "inputs");
    let mut prefixed = true;
    for input in items(inputs).map_err(fault)? {
        if !input.starts_with("KESTRIKE_").map_err(fault)? {
            prefixed = false;
            break;
        }
    }
    need(prefixed, || text!(at, " inputs"))?;
    let read_inputs =
        "the prefix pass read the inputs as an object, a string or an array of strings";
    let names = members(inputs).expect(read_inputs);
    let channel = CHANNEL.iter().filter(|end| names.holds(end)).count();
    need(channel == 0 || channel == 2, || {
        text!(at, " names half a channel")
    })?;
    let parked = contains(inputs, CHANNEL[0]).expect(read_inputs)
        && case.get("closes_on_sigterm").is_some_and(truthy);
    need(!parked, || {
        text!(
            at,
            " closes on SIGTERM while parked on its containment channel"
        )
    })?;
    for name in LANE_SET {
        let named = contains(inputs, name).expect(read_inputs)
            || env.is_some_and(|env| env.get(name).is_some());
        need(!named, || {
            text!(at, " names ", name, ", which the lane sets itself")
        })?;
    }
    need(
        matches!(member(case, "closes_on_sigterm"), Value::Bool(_)),
        || text!(at, " closes_on_sigterm"),
    )?;
    let selects = |name: &str| {
        contains(inputs, name).expect(read_inputs) || env.is_some_and(|env| env.get(name).is_some())
    };
    let [mappings, state_directory] = PATH_INPUTS;
    need(!(selects(mappings) && selects(state_directory)), || {
        text!(
            at,
            " names both ",
            mappings,
            " and ",
            state_directory,
            ", two selectors of its mappings file"
        )
    })?;
    for name in CHANNEL {
        need(!env.is_some_and(|env| env.get(name).is_some()), || {
            text!(
                at,
                " is given ",
                name,
                " by its role's env, and a case names its channel among its inputs alone"
            )
        })?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;

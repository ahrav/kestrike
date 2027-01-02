//! This module admits one run of a hit-gate campaign through the lane's judgment of its receipts and
//! the gate's hardware and route rules.
//!
//! [`admit`] reads each receipt the run names once, in the run's order, and passes the decoded
//! receipts to the [`Lane`] its caller gives. It returns a [`Refusal`] at the first failed check.
//! Before it reads a receipt, `admit` checks that the manifest is an object that holds
//! `qualification` and that `run.receipts` can be iterated. It checks each path, reads the named
//! receipt and parses its contents in
//! turn, so a failure of an earlier receipt comes ahead of a later path that is no text. After
//! `admit` reads and parses all receipts, it looks up the platforms and the qualification's profile
//! before it calls the lane. The lane's error or its first reason comes next, then, for a caller
//! whose [`Reads`] hold a run to its files, the reasons of those files and then a receipt that
//! changed behind the importer's read, then the keying of
//! each receipt's hardware by its role, a role's name that `unreserved` refuses, a section of
//! another episode, the client's role, the binding
//! of the samples by [`bound_samples`], the build environment, each role's host instance, volumes,
//! mappings digests and ENI address, a role other than the client with no bound volume, a host
//! instance or an ENI address that two roles share, and the routes between the client and each other
//! role.
//!
//! `keyed` gives the roles as a Python dict keys them: `1`, `true` and `1.0` are one role, and a text
//! is a role of its own. A role keeps the key and the place of its first receipt and the section of
//! its last, and the checks take the roles in that order.

use std::borrow::Cow;
use std::collections::BTreeMap;

use super::binding::{bound_samples_using, got, item, listed, object, read_named, under, within};
use super::cell::{member, section};
use super::parse::Decode;
use super::statistics::{fault, grow, shown};
use super::{DIGEST, Refusal, Sample, parse, unreserved};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{Text, text};

/// `Lane` judges a profile's receipts from the manifest's platforms, the profile's name, the
/// profile, the receipts, the manifest digest and the revision, and returns the reasons the receipts
/// go uncredited, empty where it credits them, or its error for a receipt it cannot judge.
pub type Lane<'l> =
    dyn Fn(&Value, &Text, &Value, &[Value], &Text, &Text) -> Result<Vec<Text>, Text> + 'l;

/// `Held` holds the receipts of one run to the files of that run: from the profile's name, the
/// revision and the receipts' paths as the run names them, in the run's order, it returns the
/// reasons the files leave the receipts uncredited, as one text, or none where they credit
/// them. Whatever keeps it from a judgment is a reason as well, so it credits only by an
/// answer that says so.
pub(super) type Held<'h> = dyn Fn(&Text, &Text, &[Value]) -> Option<Text> + 'h;

/// `Reads` is how a caller of the gate reads a run: `decode` parses each receipt and each line
/// of the samples, and `held`, where the caller gives one, holds the receipts the lane credits
/// to the files of their run. `held` reads the receipts again by their paths, so
/// [`admit_using`] takes its credit only for the bytes it read itself: it reads each receipt
/// once more behind the answer and refuses a run whose receipt is then another file than the
/// one it decoded. The command `judge` gives both; [`admit`] and
/// [`super::judge`], which read no file of a run beside a receipt, give [`parse`] alone.
#[derive(Clone, Copy)]
pub(super) struct Reads<'r> {
    pub(super) decode: Decode,
    pub(super) held: Option<&'r Held<'r>>,
}

impl Reads<'_> {
    /// The reads of a caller that takes the lane's word for the decoded receipts.
    pub(super) const fn decoded(decode: Decode) -> Self {
        Self { decode, held: None }
    }
}

/// `Admitted` holds the run's samples, the header's `source` and `previous`,
/// the digest the cell printed as `file`, the digest of the sample lines as `lines`, the plan
/// `(slots, source)`, the client's `dependencies`, null where its section holds none, and the
/// identity, as `hardware_identity` builds it: `toolchain` with the client's toolchain, then each
/// role's key with the role's host instance, PCI functions, volumes and ENI address, the roles in
/// the order of their first receipts.
#[derive(Debug)]
pub struct Admitted {
    samples: Vec<Sample>,
    source: u64,
    previous: Value,
    file: Text,
    lines: String,
    plan: (u64, u64),
    identity: Vec<(Value, Value)>,
    dependencies: Value,
}

impl Admitted {
    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }

    pub fn into_samples(self) -> Vec<Sample> {
        self.samples
    }

    pub fn identity_of(&self, key: &Value) -> Option<&Value> {
        self.identity
            .iter()
            .find(|(role, _)| python::same(role, key))
            .map(|(_, entry)| entry)
    }

    pub fn source(&self) -> u64 {
        self.source
    }

    pub fn previous(&self) -> &Value {
        &self.previous
    }

    pub fn file(&self) -> &Text {
        &self.file
    }

    pub fn lines(&self) -> &str {
        &self.lines
    }

    pub fn plan(&self) -> (u64, u64) {
        self.plan
    }

    pub fn identity(&self) -> &[(Value, Value)] {
        &self.identity
    }

    pub fn dependencies(&self) -> &Value {
        &self.dependencies
    }
}

struct Role<'a> {
    key: &'a Value,
    section: &'a Object,
    at: usize,
}

struct Placed<'a> {
    key: &'a Value,
    instance: Text,
    functions: Vec<Value>,
    volumes: Vec<Value>,
    address: Text,
    peers: Vec<&'a Value>,
}

type Paths<'a> = Box<dyn Iterator<Item = Cow<'a, Value>> + 'a>;

fn receipt_paths(receipts: &Value) -> Result<Paths<'_>, Refusal> {
    match receipts {
        Value::Array(paths) => Ok(Box::new(paths.iter().map(Cow::Borrowed))),
        Value::Object(paths) => Ok(Box::new(
            paths
                .iter()
                .map(|(path, _)| Cow::Owned(Value::String(path.clone()))),
        )),
        Value::String(paths) => Ok(Box::new(paths.code_points().map(|code| {
            Cow::Owned(Value::String(
                Text::from_code_points([code]).expect("a code point of a text"),
            ))
        }))),
        other => Err(fault(format!(
            "run.receipts cannot be iterated: {}",
            shown(other)
        ))),
    }
}

/// `keyed` keeps each role's first `key` and takes `section` and `at` from its last receipt.
/// `texts` maps a text key to its role's place in `roles`, which trails the receipt's place once a
/// receipt repeats a role.
fn keyed<'a>(receipts: &'a [Value]) -> Result<Vec<Role<'a>>, Refusal> {
    let mut roles: Vec<Role<'a>> = Vec::new();
    let mut texts: BTreeMap<&'a Text, usize> = BTreeMap::new();
    for (at, receipt) in receipts.iter().enumerate() {
        let path = format!("receipt {at}");
        let receipt = object(receipt, &path)?;
        let section = section(receipt, "hardware", &path)?;
        let path = format!("receipt {at}.hardware");
        let key = member(section, "role", &path)?;
        let found = match key {
            Value::Array(_) | Value::Object(_) => {
                return Err(fault(format!("{path}.role is no key: {}", shown(key))));
            }
            Value::String(name) => texts.get(name).copied(),
            _ => roles.iter().position(|role| {
                !matches!(role.key, Value::String(_)) && python::same(role.key, key)
            }),
        };
        match found {
            Some(slot) => (roles[slot].section, roles[slot].at) = (section, at),
            None => {
                if let Value::String(name) = key {
                    texts.insert(name, roles.len());
                }
                roles.push(Role { key, section, at });
            }
        }
    }
    Ok(roles)
}

fn holds(ids: &Value, cell: &Value, place: usize) -> Result<bool, Refusal> {
    let roles = format!("the role at place {place} of qualification.interface.roles");
    match (ids, cell) {
        (Value::Array(ids), _) => Ok(ids.iter().any(|id| python::same(id, cell))),
        (Value::String(ids), Value::String(cell)) => Ok(ids.contains(cell)),
        (Value::String(_), other) => Err(fault(format!(
            "{roles} holds a text, in which the cell is sought, and the cell is no text: {}",
            shown(other)
        ))),
        (Value::Object(_), Value::Array(_) | Value::Object(_)) => Err(fault(format!(
            "{roles} holds an object, in which the cell is sought as a key, and the cell is no key: {}",
            shown(cell)
        ))),
        (Value::Object(ids), Value::String(cell)) => Ok(ids.get_text(cell).is_some()),
        (Value::Object(_), _) => Ok(false),
        (other, _) => Err(fault(format!(
            "{roles} holds a value in which no cell can be sought: {}",
            shown(other)
        ))),
    }
}

fn client_role(q: &Object) -> Result<Text, Refusal> {
    let interface = section(q, "interface", "qualification")?;
    let roles = section(interface, "roles", "qualification.interface")?;
    for (place, (role, ids)) in roles.iter().enumerate() {
        if holds(ids, member(q, "cell", "qualification")?, place)? {
            return Ok(role.clone());
        }
    }
    Err(fault(
        "no role of qualification.interface.roles holds the cell".to_owned(),
    ))
}

fn role_refusal(id: &Text, key: &Value, rest: &str) -> Refusal {
    Refusal::refused(text!("run ", id, " role ", python::str_of(key), rest))
}

fn placed<'a>(id: &Text, role: &Role<'a>) -> Result<Placed<'a>, Refusal> {
    let named = |rest: &str| role_refusal(id, role.key, rest);
    let path = format!("receipt {}.hardware", role.at);
    let host = under(got(role.section, "host"), &format!("{path}.host"))?;
    let instance = match within(host, "instance") {
        Value::String(instance) if !instance.is_empty() => instance.clone(),
        _ => return Err(named(" records no host instance")),
    };
    let path = format!("{path}.cases");
    let mut cases = Vec::new();
    for (at, case) in listed(role.section.get("cases"), &path)?.iter().enumerate() {
        cases.push(item(case, &path, at)?);
    }
    let mut paired = Vec::new();
    for (at, case) in cases.into_iter().enumerate() {
        let mapping = under(got(case, "mappings"), &format!("{path}[{at}].mappings"))?;
        paired.push((case, mapping));
    }
    let volumes: Vec<Value> = paired
        .iter()
        .map(|&(_, mapping)| within(mapping, "volume").clone())
        .collect();
    if !volumes.iter().all(|volume| match volume {
        Value::Null => true,
        Value::String(volume) => !volume.is_empty(),
        _ => false,
    }) {
        return Err(named(&format!(
            " records a malformed volume {}",
            python::repr(&Value::Array(volumes))
        )));
    }
    for &(case, mapping) in &paired {
        let before = within(mapping, "sha256");
        let kept = match before {
            Value::String(digest) => {
                DIGEST.fullmatch(digest) && python::equal(got(case, "mappings_after"), before)
            }
            _ => false,
        };
        if !kept {
            return Err(named(
                "'s mappings file has another digest at its case's end than before it, or none",
            ));
        }
    }
    let addresses: Vec<&Value> = paired
        .iter()
        .map(|&(_, mapping)| within(mapping, "address"))
        .collect();
    let address = match addresses.first() {
        Some(Value::String(first))
            if addresses.iter().all(|address| {
                matches!(address, Value::String(text) if !text.is_empty() && text == first)
            }) =>
        {
            first.clone()
        }
        _ => return Err(named(" records no ENI address")),
    };
    let functions = paired
        .iter()
        .map(|&(_, mapping)| within(mapping, "functions").clone())
        .collect();
    let mut peers = Vec::new();
    for (at, &(case, _)) in paired.iter().enumerate() {
        let inputs = under(got(case, "inputs"), &format!("{path}[{at}].inputs"))?;
        peers.push(within(inputs, "KESTRIKE_PEER"));
    }
    Ok(Placed {
        key: role.key,
        instance,
        functions,
        volumes,
        address,
        peers,
    })
}

const ENTRIES: &str = "the entries of a listed peer";

/// `listing` writes the entries of `peer` between its commas as a bracketed list. It trims each entry
/// with [`Text::strip`], writes it with [`Text::repr`] and puts `, ` between two entries. It reserves
/// each entry's bytes through [`grow`] before it writes them, the closing bracket's with the last
/// entry's, and returns the fault of a reservation that fails.
fn listing(peer: &Text) -> Result<String, Refusal> {
    let mut written = Vec::new();
    let mut start = 0;
    let mut pieces = peer.as_bytes().split(|&byte| byte == b',').peekable();
    while let Some(piece) = pieces.next() {
        let mut entry = Text::new();
        entry.push_range(peer, start..start + piece.len());
        start += piece.len() + 1;
        let entry = entry.strip().repr();
        let lead = if written.is_empty() { "[" } else { ", " };
        let close = if pieces.peek().is_some() { "" } else { "]" };
        grow(
            &mut written,
            lead.len() + entry.len() + close.len(),
            ENTRIES,
        )?;
        for part in [lead, &entry, close] {
            written.extend_from_slice(part.as_bytes());
        }
    }
    Ok(String::from_utf8(written).expect("the buffer holds whole texts"))
}

/// `strays` returns `None` for a text peer with no comma that [`Text::strip`] trims to `address`. For
/// any other peer it returns what the refusal lists: the [`listing`] of a text, and `None` as
/// [`python::repr`] writes it for a peer that is no text.
fn strays(peer: &Value, address: &Text) -> Result<Option<String>, Refusal> {
    match peer {
        Value::String(peer) if !peer.as_bytes().contains(&b',') && peer.strip() == *address => {
            Ok(None)
        }
        Value::String(peer) => listing(peer).map(Some),
        _ => Ok(Some(python::repr(&Value::Null))),
    }
}

/// `hardware_identity` pairs the text `toolchain` with `toolchain` and then each placement's key with
/// its hardware. `admit` passes placements of distinct keys, as `keyed` gives them, behind its
/// refusal of a role named `toolchain`, so the first pair alone holds that key.
fn hardware_identity(toolchain: &Value, places: Vec<Placed<'_>>) -> Vec<(Value, Value)> {
    let mut identity = vec![(Value::String(Text::from("toolchain")), toolchain.clone())];
    for place in places {
        let mut entry = Object::new();
        entry.insert("instance", Value::String(place.instance));
        entry.insert("functions", Value::Array(place.functions));
        entry.insert("volumes", Value::Array(place.volumes));
        entry.insert("address", Value::String(place.address));
        identity.push((place.key.clone(), Value::Object(entry)));
    }
    identity
}

/// `document` is the manifest for `run`, and `digest` is its digest.
/// `revision` is the revision `lane` checks receipts against. `seed` is the workload seed. `admit`
/// reads each receipt once, in the run's order, and asks `lane` once, with every decoded receipt.
/// Each role's section must name `id`, the run's id that the caller supplies beside `run`, as its
/// `episode`, and `admit` refuses a section of another episode as `run <id> ran in another episode`.
/// `admit` holds each receipt's role to `unreserved`. The caller holds the manifest's roles to it
/// by passing a manifest that [`super::check`] took. `admit` reads no file of a run beside a
/// receipt: it takes the word of `lane` for the decoded receipts. The command `judge` holds the
/// receipts that its lane credits to the files of their run as well: it asks the hardware
/// lane's own command `judge` for the run's receipts by their paths, once for a run, and
/// prefixes that judge's reasons as it does the lane's first, so a client's receipt and samples
/// of one run beside an owner's receipt of another are refused there, and so is a receipt
/// whose run's log says otherwise than it. Behind that judge's credit it reads each receipt
/// once more and refuses the run where a receipt's bytes are no longer the ones it decoded.
///
/// # Errors
///
/// `admit` returns the first error in the module's check order. The read of a receipt returns the
/// errors of [`super::read_file`] and its parse the errors of [`parse`]. A path that is no text or
/// does not open, a file past the read limit and bytes that are no JSON return
/// [`super::Kind::Refused`]. A failed read of an opened file and a reservation that fails return a
/// fault. `admit` prefixes the lane's first reason with `run <id> is uncredited: ` and returns it
/// as [`super::Kind::Refused`]. `admit` returns [`Refusal::fault`] with the lane's
/// error, and where the manifest's `profiles` is no object. It checks the roles other than the
/// client in the order of each role's first receipt. `admit` takes each role's section from its last
/// receipt. A fault of a role's host, cases, mappings or inputs names that last receipt, a fault of
/// the keying names the receipt being keyed, and a fault of the samples' binding names no receipt.
pub fn admit(
    lane: &Lane<'_>,
    document: &Value,
    digest: &Text,
    run: &Object,
    id: &Text,
    revision: &Text,
    seed: u64,
) -> Result<Admitted, Refusal> {
    admit_using(
        lane,
        document,
        digest,
        run,
        id,
        (revision, seed),
        Reads::decoded(parse),
    )
}

/// `changed` reads each receipt of `paths` once more and returns a reason for the first whose
/// bytes have another SHA-256 than `digests` holds for it, the digest of the bytes the importer
/// decoded: a judge that read the receipts by their paths between the two reads judged those
/// bytes unless the file changed twice in between.
fn changed(paths: &[Value], digests: &[String]) -> Result<Option<Text>, Refusal> {
    for (path, digest) in paths.iter().zip(digests) {
        if python::hexdigest(&read_named(path, "receipt")?) != *digest {
            return Ok(Some(text!(
                "receipt ",
                python::repr(path),
                " changed between the gate's read and the hardware lane's judgment of the \
                 run's files"
            )));
        }
    }
    Ok(None)
}

pub(super) fn admit_using(
    lane: &Lane<'_>,
    document: &Value,
    digest: &Text,
    run: &Object,
    id: &Text,
    (revision, seed): (&Text, u64),
    reads: Reads<'_>,
) -> Result<Admitted, Refusal> {
    let decode = reads.decode;
    let document = object(document, "the manifest")?;
    let q = member(document, "qualification", "the manifest")?;
    let mut receipts = Vec::new();
    let (mut paths, mut digests) = (Vec::new(), Vec::new());
    for path in receipt_paths(member(run, "receipts", "run")?)? {
        let data = read_named(&path, "receipt")?;
        receipts.push(decode(&data, &text!("receipt ", python::str_of(&path)))?);
        if reads.held.is_some() {
            digests.push(python::hexdigest(&data));
            paths.push(path.into_owned());
        }
    }
    let platforms = member(document, "platforms", "the manifest")?;
    let q = object(q, "qualification")?;
    let name = member(q, "profile", "qualification")?;
    let profiles = object(
        member(document, "profiles", "the manifest")?,
        "the manifest's profiles",
    )?;
    let profile = match name {
        Value::String(name) => profiles.get_text(name).map(|profile| (name, profile)),
        _ => None,
    };
    let Some((name, profile)) = profile else {
        return Err(fault(
            "the manifest's profiles hold no profile of qualification.profile".to_owned(),
        ));
    };
    let reasons =
        lane(platforms, name, profile, &receipts, digest, revision).map_err(Refusal::fault)?;
    let first = match (reasons.into_iter().next(), reads.held) {
        (None, Some(held)) => match held(name, revision, &paths) {
            None => changed(&paths, &digests)?,
            reasons => reasons,
        },
        (first, _) => first,
    };
    if let Some(first) = first {
        return Err(Refusal::refused(text!(
            "run ",
            id,
            " is uncredited: ",
            first
        )));
    }
    let roles = keyed(&receipts)?;
    for role in &roles {
        if let Value::String(name) = role.key {
            unreserved(text!("run ", id, " "), name)?;
        }
    }
    let episode = Value::String(id.clone());
    if roles
        .iter()
        .any(|role| !python::equal(got(role.section, "episode"), &episode))
    {
        return Err(Refusal::refused(text!(
            "run ",
            id,
            " ran in another episode"
        )));
    }
    let client = Value::String(client_role(q)?);
    let Some(client_at) = roles
        .iter()
        .position(|role| python::same(role.key, &client))
    else {
        return Err(fault(
            "the receipts hold no section of the client's role".to_owned(),
        ));
    };
    let section = roles[client_at].section;
    let bound = bound_samples_using(section, run, q, seed, decode)?;
    if !python::equal(
        got(section, "build_environment"),
        member(q, "build_environment", "qualification")?,
    ) {
        return Err(Refusal::refused(text!(
            "run ",
            id,
            " built under another environment than the qualification declares"
        )));
    }
    let mut places = Vec::new();
    for role in &roles {
        places.push(placed(id, role)?);
    }
    checked_routes(id, &places, client_at)?;
    let (slots, source) = (bound.slots(), bound.source());
    let (header, samples, file, lines) = bound.into_parts();
    Ok(Admitted {
        source,
        previous: got(&header, "previous").clone(),
        plan: (slots, source),
        samples,
        file,
        lines,
        identity: hardware_identity(got(section, "toolchain"), places),
        dependencies: got(section, "dependencies").clone(),
    })
}

fn checked_routes(id: &Text, places: &[Placed<'_>], client_at: usize) -> Result<(), Refusal> {
    let others = || {
        places
            .iter()
            .enumerate()
            .filter(|(at, _)| *at != client_at)
            .map(|(_, place)| place)
    };
    for place in others() {
        if place.volumes.is_empty() || !place.volumes.iter().all(python::truthy) {
            return Err(role_refusal(id, place.key, " records no bound volume"));
        }
    }
    let instances: Vec<&Text> = places.iter().map(|place| &place.instance).collect();
    let addresses: Vec<&Text> = places.iter().map(|place| &place.address).collect();
    for (what, values) in [("host", instances), ("ENI address", addresses)] {
        let shared = values
            .iter()
            .filter(|value| values.iter().filter(|other| other == value).count() > 1)
            .min();
        if let Some(shared) = shared {
            return Err(Refusal::refused(text!(
                "run ",
                id,
                "'s roles share the ",
                what,
                " ",
                shared.repr(),
                "; the gate measures a remote client"
            )));
        }
    }
    let own = &places[client_at];
    for place in others() {
        if let Some(stray) = own
            .peers
            .iter()
            .find(|peer| !matches!(peer, Value::String(peer) if *peer == place.address))
        {
            return Err(Refusal::refused(text!(
                "run ",
                id,
                "'s client routes to ",
                python::repr(stray),
                ", not role ",
                python::str_of(place.key),
                "'s address ",
                place.address.repr()
            )));
        }
        for peer in &place.peers {
            if let Some(listed) = strays(peer, &own.address)? {
                return Err(role_refusal(
                    id,
                    place.key,
                    &format!(
                        " lists peers {listed}, not the one client {}",
                        own.address.repr()
                    ),
                ));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "admission_tests.rs"]
mod tests;

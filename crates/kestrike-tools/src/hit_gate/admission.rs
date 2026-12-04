use std::borrow::Cow;
use std::collections::BTreeMap;

use super::binding::{got, item, listed, member, object, read_named, under, within};
use super::statistics::{fault, shown};
use super::{DIGEST, Refusal, Sample, bound_samples, parse};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{Text, text};

/// `Lane` judges a profile's receipts from the manifest's platforms, the profile's name, the
/// profile, the receipts, the manifest digest and the revision, and returns the reasons the receipts
/// go uncredited, empty where it credits them, or its error for a receipt it cannot judge.
pub type Lane<'l> =
    dyn Fn(&Value, &Text, &Value, &[Value], &Text, &Text) -> Result<Vec<Text>, Text> + 'l;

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

fn keyed<'a>(receipts: &'a [Value]) -> Result<Vec<Role<'a>>, Refusal> {
    let mut roles: Vec<Role<'a>> = Vec::new();
    let mut texts: BTreeMap<&'a Text, usize> = BTreeMap::new();
    for (at, receipt) in receipts.iter().enumerate() {
        let path = format!("receipt {at}");
        let receipt = object(receipt, &path)?;
        let hardware = member(receipt, "hardware", &path)?;
        let path = format!("receipt {at}.hardware");
        let section = object(hardware, &path)?;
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
    let interface = member(q, "interface", "qualification")?;
    let interface = object(interface, "qualification.interface")?;
    let roles = member(interface, "roles", "qualification.interface")?;
    let roles = object(roles, "qualification.interface.roles")?;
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

fn commas(peer: &Text) -> Vec<Value> {
    let mut parts = Vec::new();
    let mut part = Text::new();
    for code in peer.code_points() {
        if code == u32::from(b',') {
            parts.push(Value::String(std::mem::take(&mut part).strip()));
        } else {
            part.push_code_point(code).expect("a code point of a text");
        }
    }
    parts.push(Value::String(part.strip()));
    parts
}

fn lists_only(peer: &Value, address: &Text) -> bool {
    matches!(peer, Value::String(peer) if !peer.as_bytes().contains(&b',') && peer.strip() == *address)
}

fn hardware_identity(toolchain: &Value, places: Vec<Placed<'_>>) -> Vec<(Value, Value)> {
    let mut identity = vec![(Value::String(Text::from("toolchain")), toolchain.clone())];
    for place in places {
        let mut entry = Object::new();
        entry.insert("instance", Value::String(place.instance));
        entry.insert("functions", Value::Array(place.functions));
        entry.insert("volumes", Value::Array(place.volumes));
        entry.insert("address", Value::String(place.address));
        if python::same(&identity[0].0, place.key) {
            identity[0].1 = Value::Object(entry);
        } else {
            identity.push((place.key.clone(), Value::Object(entry)));
        }
    }
    identity
}

/// `admit` takes the run's id as `id`, and returns [`Refusal::fault`] where the manifest's
/// `profiles` is no object. It checks the roles other than the client in the order of each role's
/// first receipt, and a role's section, like the receipt a fault names, is its last receipt's.
pub fn admit(
    lane: &Lane<'_>,
    document: &Value,
    digest: &Text,
    run: &Object,
    id: &Text,
    revision: &Text,
    seed: u64,
) -> Result<Admitted, Refusal> {
    let document = object(document, "the manifest")?;
    let q = member(document, "qualification", "the manifest")?;
    let mut receipts = Vec::new();
    for path in receipt_paths(member(run, "receipts", "run")?)? {
        let data = read_named(&path, "receipt")?;
        receipts.push(parse(&data, &text!("receipt ", python::str_of(&path)))?);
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
    if let Some(first) = reasons.first() {
        return Err(Refusal::refused(text!(
            "run ",
            id,
            " is uncredited: ",
            first
        )));
    }
    let roles = keyed(&receipts)?;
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
    let bound = bound_samples(section, run, q, seed)?;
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
            if !lists_only(peer, &own.address) {
                let listed = match peer {
                    Value::String(peer) => Value::Array(commas(peer)),
                    _ => Value::Null,
                };
                return Err(role_refusal(
                    id,
                    place.key,
                    &format!(
                        " lists peers {}, not the one client {}",
                        python::repr(&listed),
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

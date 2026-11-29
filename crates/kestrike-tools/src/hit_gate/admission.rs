use std::borrow::Cow;

use super::binding::{got, item, listed, member, object, read_named, under, within};
use super::statistics::{fault, shown};
use super::{DIGEST, Refusal, Sample, bound_samples, parse};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{Text, text};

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

type Named<'a> = Box<dyn Iterator<Item = Cow<'a, Value>> + 'a>;

fn named(receipts: &Value) -> Result<Named<'_>, Refusal> {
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
    for (at, receipt) in receipts.iter().enumerate() {
        let path = format!("receipt {at}");
        let receipt = object(receipt, &path)?;
        let hardware = member(receipt, "hardware", &path)?;
        let path = format!("receipt {at}.hardware");
        let section = object(hardware, &path)?;
        let key = member(section, "role", &path)?;
        if matches!(key, Value::Array(_) | Value::Object(_)) {
            return Err(fault(format!("{path}.role is no key: {}", shown(key))));
        }
        match roles.iter_mut().find(|role| python::same(role.key, key)) {
            Some(role) => (role.section, role.at) = (section, at),
            None => roles.push(Role { key, section, at }),
        }
    }
    Ok(roles)
}

fn holds(ids: &Value, cell: &Value) -> Result<bool, Refusal> {
    const ROLES: &str = "qualification.interface.roles";
    match (ids, cell) {
        (Value::Array(ids), _) => Ok(ids.iter().any(|id| python::same(id, cell))),
        (Value::String(ids), Value::String(cell)) => Ok(ids.contains(cell)),
        (Value::String(_), other) => Err(fault(format!(
            "{ROLES} holds a text, in which the cell is sought, and the cell is no text: {}",
            shown(other)
        ))),
        (Value::Object(_), Value::Array(_) | Value::Object(_)) => Err(fault(format!(
            "{ROLES} holds an object, in which the cell is sought as a key, and the cell is no key: {}",
            shown(cell)
        ))),
        (Value::Object(ids), Value::String(cell)) => Ok(ids.get_text(cell).is_some()),
        (Value::Object(_), _) => Ok(false),
        (other, _) => Err(fault(format!(
            "{ROLES} holds a value in which no cell can be sought: {}",
            shown(other)
        ))),
    }
}

fn client_role(q: &Object) -> Result<Text, Refusal> {
    let interface = member(q, "interface", "qualification")?;
    let interface = object(interface, "qualification.interface")?;
    let roles = member(interface, "roles", "qualification.interface")?;
    let roles = object(roles, "qualification.interface.roles")?;
    for (role, ids) in roles.iter() {
        if holds(ids, member(q, "cell", "qualification")?)? {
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
    let mut mappings = Vec::new();
    for (at, &case) in cases.iter().enumerate() {
        mappings.push(under(
            got(case, "mappings"),
            &format!("{path}[{at}].mappings"),
        )?);
    }
    let volumes: Vec<Value> = mappings
        .iter()
        .map(|&m| within(m, "volume").clone())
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
    for (&case, &mapping) in cases.iter().zip(&mappings) {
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
    let addresses: Vec<&Value> = mappings.iter().map(|&m| within(m, "address")).collect();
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
    let functions = mappings
        .iter()
        .map(|&m| within(m, "functions").clone())
        .collect();
    let mut peers = Vec::new();
    for (at, &case) in cases.iter().enumerate() {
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
    let mut part = Vec::new();
    for code in peer.code_points() {
        if code == u32::from(b',') {
            parts.push(std::mem::take(&mut part));
        } else {
            part.push(code);
        }
    }
    parts.push(part);
    parts
        .into_iter()
        .map(|codes| Value::String(Text::from_code_points(codes).unwrap_or_default().strip()))
        .collect()
}

fn hardware_identity(toolchain: &Value, places: Vec<Placed<'_>>) -> Vec<(Value, Value)> {
    let mut identity = vec![(Value::String(Text::from("toolchain")), toolchain.clone())];
    for place in places {
        let mut entry = Object::new();
        entry.insert("instance", Value::String(place.instance));
        entry.insert("functions", Value::Array(place.functions));
        entry.insert("volumes", Value::Array(place.volumes));
        entry.insert("address", Value::String(place.address));
        match identity
            .iter_mut()
            .find(|(key, _)| python::same(key, place.key))
        {
            Some((_, slot)) => *slot = Value::Object(entry),
            None => identity.push((place.key.clone(), Value::Object(entry))),
        }
    }
    identity
}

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
    for path in named(member(run, "receipts", "run")?)? {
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
    let client = Value::Array(vec![Value::String(own.address.clone())]);
    for place in others() {
        let wanted = Value::String(place.address.clone());
        if let Some(stray) = own.peers.iter().find(|peer| !python::equal(peer, &wanted)) {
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
            let listed = match peer {
                Value::String(peer) => Value::Array(commas(peer)),
                _ => Value::Null,
            };
            if !python::equal(&listed, &client) {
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

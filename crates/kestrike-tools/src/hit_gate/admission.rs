use super::binding::{got, item, listed, member, members, object, read_named};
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
    key: Value,
    section: &'a Object,
}

struct Placed {
    instance: Text,
    functions: Vec<Value>,
    volumes: Vec<Value>,
    address: Text,
    peers: Vec<Value>,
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
        match roles.iter_mut().find(|role| python::same(&role.key, key)) {
            Some(role) => role.section = section,
            None => roles.push(Role {
                key: key.clone(),
                section,
            }),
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

fn placed(id: &Text, role: &Role<'_>) -> Result<Placed, Refusal> {
    let named =
        |rest: &str| Refusal::refused(text!("run ", id, " role ", python::str_of(&role.key), rest));
    let host = got(role.section, "host");
    let instance = if python::truthy(host) {
        got(object(host, "a section's host")?, "instance")
    } else {
        &Value::Null
    };
    let instance = match instance {
        Value::String(instance) if !instance.is_empty() => instance.clone(),
        _ => return Err(named(" records no host instance")),
    };
    const CASES: &str = "a section's cases";
    let mut cases = Vec::new();
    for (at, case) in listed(role.section.get("cases"), CASES)?.iter().enumerate() {
        cases.push(item(case, CASES, at)?);
    }
    let empty = Value::Object(Object::new());
    let mut mappings = Vec::new();
    for (at, case) in cases.iter().enumerate() {
        let found = got(case, "mappings");
        let found = if python::truthy(found) { found } else { &empty };
        mappings.push(object(found, &format!("{CASES}[{at}].mappings"))?);
    }
    let volumes: Vec<Value> = mappings.iter().map(|m| got(m, "volume").clone()).collect();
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
    for (case, mapping) in cases.iter().zip(&mappings) {
        let before = got(mapping, "sha256");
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
    let addresses: Vec<&Value> = mappings.iter().map(|m| got(m, "address")).collect();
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
        .map(|m| got(m, "functions").clone())
        .collect();
    let mut peers = Vec::new();
    for (at, case) in cases.iter().enumerate() {
        let inputs = got(case, "inputs");
        peers.push(if python::truthy(inputs) {
            got(
                object(inputs, &format!("{CASES}[{at}].inputs"))?,
                "KESTRIKE_PEER",
            )
            .clone()
        } else {
            Value::Null
        });
    }
    Ok(Placed {
        instance,
        functions,
        volumes,
        address,
        peers,
    })
}

fn commas(peer: &Text) -> Vec<Text> {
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
        .map(|codes| Text::from_code_points(codes).unwrap_or_default().strip())
        .collect()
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
    let paths = members(member(run, "receipts", "run")?, "run.receipts")?;
    let mut receipts = Vec::new();
    for path in paths.iter() {
        let data = read_named(path, "receipt")?;
        receipts.push(parse(&data, &text!("receipt ", python::str_of(path)))?);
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
        .position(|role| python::same(&role.key, &client))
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
    checked_routes(id, &roles, &places, client_at)?;
    let (slots, source) = (bound.slots(), bound.source());
    let (header, samples, file, lines) = bound.into_parts();
    let mut identity = vec![(
        Value::String(Text::from("toolchain")),
        got(section, "toolchain").clone(),
    )];
    for (role, place) in roles.iter().zip(places) {
        let mut entry = Object::new();
        entry.insert("instance", Value::String(place.instance));
        entry.insert("functions", Value::Array(place.functions));
        entry.insert("volumes", Value::Array(place.volumes));
        entry.insert("address", Value::String(place.address));
        match identity
            .iter_mut()
            .find(|(key, _)| python::same(key, &role.key))
        {
            Some((_, slot)) => *slot = Value::Object(entry),
            None => identity.push((role.key.clone(), Value::Object(entry))),
        }
    }
    Ok(Admitted {
        source,
        previous: got(&header, "previous").clone(),
        plan: (slots, source),
        samples,
        file,
        lines,
        identity,
        dependencies: got(section, "dependencies").clone(),
    })
}

fn checked_routes(
    id: &Text,
    roles: &[Role<'_>],
    places: &[Placed],
    client_at: usize,
) -> Result<(), Refusal> {
    let role_named = |at: usize, rest: &str| {
        Refusal::refused(text!(
            "run ",
            id,
            " role ",
            python::str_of(&roles[at].key),
            rest
        ))
    };
    let others: Vec<usize> = (0..roles.len()).filter(|&at| at != client_at).collect();
    for &at in &others {
        let volumes = &places[at].volumes;
        if volumes.is_empty() || !volumes.iter().all(python::truthy) {
            return Err(role_named(at, " records no bound volume"));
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
    for &at in &others {
        let address = &places[at].address;
        let wanted = Value::String(address.clone());
        if let Some(stray) = own.peers.iter().find(|peer| !python::equal(peer, &wanted)) {
            return Err(Refusal::refused(text!(
                "run ",
                id,
                "'s client routes to ",
                python::repr(stray),
                ", not role ",
                python::str_of(&roles[at].key),
                "'s address ",
                address.repr()
            )));
        }
        for peer in &places[at].peers {
            let listed = match peer {
                Value::String(peer) => Some(commas(peer)),
                _ => None,
            };
            if !matches!(&listed, Some(listed) if listed.len() == 1 && listed[0] == own.address) {
                let written = listed.map_or_else(
                    || "None".to_owned(),
                    |listed| {
                        python::repr(&Value::Array(
                            listed.into_iter().map(Value::String).collect(),
                        ))
                    },
                );
                return Err(role_named(
                    at,
                    &format!(
                        " lists peers {written}, not the one client {}",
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

//! The selection of a release's list from what the build record binds, the deployment's
//! records and the files laid on its hosts, and each refusal that leaves no descriptor.
//!
//! EXACT-LIST: the list holds exactly the target, each digest a roster host reports, a stale
//! report's among them, and each digest a roster host can start. One digest has one entry, with
//! every ground for which it stands: the grounds of several hosts for one digest are merged,
//! none is dropped. No other digest has an entry: an output that prints a set has none for
//! printing it, and a build that a host's record lists as run there has none on that history.
//!
//! BOUND-THROUGH-THE-RECORD: each entry's digest and its set come through the build record
//! alone. A selected digest that is no output of the record has no bound set and leaves no
//! descriptor; no set is typed, borrowed from another output or taken from a deployment's file.
//!
//! LAID-BYTES: the writer computes the SHA-256 of each laid file itself and holds it to the
//! record's output of the file's last name. The target stands only behind one laid file or more
//! of the owner's name, and a digest that a host can start only behind a laid file of that host
//! with those bytes. A reported digest needs no laid file: the file that reported can be gone.

use std::collections::BTreeMap;

use super::bound::Output;
use super::form::{Descriptor, Entry, Ground, Source};
use super::site::{Deployment, Host, Site};
use crate::tools::build_record::OWNER;

/// One site file as it was read: the path as it is shown, the SHA-256 of the file and the
/// record it holds.
pub(super) struct Read<'a> {
    pub(super) path: &'a str,
    pub(super) digest: &'a str,
    pub(super) site: Site<'a>,
}

/// One laid file: the host it was laid on, the path as it is shown, the last name of the path
/// and the SHA-256 the writer computed over the file.
pub(super) struct Laid<'a> {
    pub(super) host: &'a str,
    pub(super) path: &'a str,
    pub(super) name: &'a str,
    pub(super) digest: &'a str,
}

/// The one deployment record among `sites` with the SHA-256 of its file, or the refusal's line
/// for another count than one.
fn deployment<'a>(sites: &'a [Read<'a>]) -> Result<(&'a Deployment<'a>, &'a str), String> {
    let mut records = sites.iter().filter_map(|read| match &read.site {
        Site::Deployment(record) => Some((record, read.digest)),
        Site::Host(_) => None,
    });
    match (records.next(), records.count()) {
        (Some(record), 0) => Ok(record),
        (first, further) => Err(format!(
            "refused: {} deployment records are given, not one",
            further + usize::from(first.is_some())
        )),
    }
}

/// What the descriptor states of the release that `record`, the build record with the SHA-256
/// `digest`, the site files `sites` and the laid files `laid` describe (EXACT-LIST,
/// BOUND-THROUGH-THE-RECORD, LAID-BYTES).
///
/// # Errors
///
/// One line for each cause that leaves no descriptor, each opening with `refused:`.
pub(super) fn selected<'a>(
    digest: &'a str,
    (revision, outputs): (&str, &'a [Output<'a>]),
    sites: &'a [Read<'a>],
    laid: &[Laid<'a>],
) -> Result<Descriptor<'a>, Vec<String>> {
    let (site, from) = deployment(sites).map_err(|line| vec![line])?;
    let mut refusals = Vec::new();
    if site.customers != "none" {
        refusals.push(format!(
            "refused: the deployment record states customers={}: a descriptor is written for a \
             deployment that serves no customer",
            site.customers
        ));
    }
    if site.revision != revision {
        refusals.push(format!(
            "refused: the deployment record states the revision {}, and the build record the \
             revision {revision}: a descriptor describes one build of one revision",
            site.revision
        ));
    }
    if site.id.is_none() {
        refusals.push(
            "refused: the deployment record states no release id, and a build record states \
             none: where no record states the id, nothing is written"
                .to_owned(),
        );
    }
    // The host records of the roster's hosts, in the order of the hosts' names.
    let mut hosts: BTreeMap<&str, (&Host<'_>, &str)> = BTreeMap::new();
    for read in sites {
        let Site::Host(host) = &read.site else {
            continue;
        };
        let path = read.path;
        if host.deployment != site.name {
            refusals.push(format!(
                "refused: the host record {path} is of the deployment {}, not of {}",
                host.deployment, site.name
            ));
        } else if !site.roster.contains(&host.name) {
            refusals.push(format!(
                "refused: the host record {path} is of the host {}, which the roster does not name",
                host.name
            ));
        } else if hosts.insert(host.name, (host, read.digest)).is_some() {
            refusals.push(format!(
                "refused: two host records are of the host {}",
                host.name
            ));
        }
    }
    for host in &site.roster {
        if !hosts.contains_key(host) {
            refusals.push(format!(
                "refused: the roster names the host {host}, and no host record of it is given: \
                 every roster record is required"
            ));
        }
    }
    let owner = outputs.iter().find(|output| output.name == OWNER);
    if owner.is_none() {
        refusals.push(format!(
            "refused: the build record names no output {OWNER}, whose digest is the target: the \
             target's entry is required and missing"
        ));
    }
    for file in laid {
        let Laid {
            host,
            path,
            name,
            digest,
        } = file;
        let output = outputs.iter().find(|output| output.name == *name);
        if !site.roster.contains(host) {
            refusals.push(format!(
                "refused: the laid file {path} is of the host {host}, which the roster does not \
                 name"
            ));
        } else if output.is_none() {
            refusals.push(format!(
                "refused: the laid file {path} is named {name}, which is no output of the build \
                 record"
            ));
        } else if let Some(output) = output.filter(|output| output.own != *digest) {
            refusals.push(format!(
                "refused: the laid file {path} holds the SHA-256 {digest}, and the build record \
                 names {name} by {}",
                output.own
            ));
        }
    }
    if let Some(owner) = owner.filter(|_| !laid.iter().any(|file| file.name == OWNER)) {
        refusals.push(format!(
            "refused: no laid file is named {OWNER}: the target {} is verified by the SHA-256 of \
             no laid bytes",
            owner.own
        ));
    }
    // Each selected digest with its grounds, in the rising order of the digests.
    let mut grounds: BTreeMap<&str, Vec<Ground<'_>>> = BTreeMap::new();
    for (name, (host, record)) in &hosts {
        let at = |line: usize| Source {
            kind: "host-record",
            digest: record,
            line,
        };
        let reported = host.reported.map(|(digest, stale, line)| {
            let reason = if stale { "reported-stale" } else { "reported" };
            (digest, reason, "reports", line)
        });
        let startable = host.startable.iter();
        let startable = startable.map(|(digest, line)| (*digest, "startable", "can start", *line));
        for (digest, reason, verb, line) in reported.into_iter().chain(startable) {
            let source = at(line);
            let held = |file: &Laid<'_>| file.host == *name && file.digest == digest;
            if reason == "startable" && !laid.iter().any(held) {
                refusals.push(format!(
                    "refused: the host {name} can start {digest} by its record ({source}), and \
                     no laid file of that host holds those bytes"
                ));
            }
            if !outputs.iter().any(|output| output.own == digest) {
                refusals.push(format!(
                    "refused: the digest {digest}, which the host {name} {verb} ({source}), is \
                     no output of the build record: it has no set bound by the build's record, \
                     and a digest with no bound set returns the question to the ruling"
                ));
            }
            grounds.entry(digest).or_default().push(Ground {
                reason,
                host: name,
                source,
            });
        }
    }
    let (Some(owner), Some(id), true) = (owner, site.id, refusals.is_empty()) else {
        return Err(refusals);
    };
    let stated = |(value, line): (&'a str, usize)| {
        let source = Source {
            kind: "deployment-record",
            digest: from,
            line,
        };
        (value, source)
    };
    let target = Entry {
        output: owner,
        grounds: grounds.remove(owner.own).unwrap_or_default(),
    };
    let further = grounds.into_iter().filter_map(|(digest, grounds)| {
        let output = outputs.iter().find(|output| output.own == digest)?;
        Some(Entry { output, grounds })
    });
    Ok(Descriptor {
        record: digest,
        id: stated(id),
        configuration: site.configuration.map(stated),
        policy: site.policy.map(stated),
        colors: site.colors.map(stated),
        target,
        further: further.collect(),
    })
}

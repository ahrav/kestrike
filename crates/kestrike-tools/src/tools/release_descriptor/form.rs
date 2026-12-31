//! The descriptor's text.
//!
//! DESCRIPTOR-FORM: a descriptor is these lines, in this order, each ended by a line feed:
//!
//! ```text
//! release-descriptor=1
//! id=<number> source=<source>
//! target-sha256=<digest> source=<source>
//! configuration-sha256=<digest> source=<source>
//! policy=<number> source=<source>
//! color-order=<color>,<color> source=<source>
//! entries=<count>
//! <the five sentences of SENTENCES, one a line>
//! entry=<digest> output=<name> printer=<name> set-printed-by=<digest> source=<source> grounds=<count> rows=<count>
//! ground=target source=<source>
//! ground=reported host=<name> source=<source>
//! ground=reported-stale host=<name> source=<source>
//! ground=startable host=<name> source=<source>
//! format-set=1
//! executable-sha256=<digest>
//! family=<name> reads=<low>-<high> writes=<low>-<high>
//! end-release-descriptor=1
//! ```
//!
//! A source is `<kind>:<digest>:<line>`: the kind of the record a value was taken from,
//! `build-record`, `deployment-record` or `host-record`, the SHA-256 of that record's file and
//! the line of it, counted from 1. A member behind the target that no record states is its key
//! and ` source=none`, and states no value: it is never given a default. A color order is
//! written in its source's order.
//!
//! The target's entry stands first and opens its grounds with the one `ground=target`, whose
//! source is the build record's line of `kestrike-owner`. The further entries stand in the
//! rising order of their digests, one entry a digest. An entry's grounds of hosts stand in the
//! order of the hosts' names, a host's report ahead of its `startable`, and `grounds=` counts
//! every ground line of the entry. An entry's set is the form line, the digest line with the
//! entry's digest and the rows of the print that the build record binds to that digest: for
//! the owner, which prints none, the rows of the build's inspector, which the entry's line
//! names with the inspector's digest beside the owner's. `kestrike-inspect formats release`
//! reads this form and refuses a file that departs from it.

use std::fmt;

use super::bound::Output;

/// The five sentences every descriptor carries behind its count of entries, each one line: what
/// the descriptor does not show and who wrote it.
pub(super) const SENTENCES: [&str; 5] = [
    "The target runs no owner. The owner's declared format set is unread.",
    "The default file only refuses and reads and writes no sealed root.",
    "This descriptor was written from the build's record, for a deployment that serves no customer, by the people who took the step. No release pipeline and no controller wrote it.",
    "No gate took it and it shows nothing of a send.",
    "It is not the release a gate-opening change would roll out; step 11 is taken again whole, with its own comparison record, for that release.",
];

/// Where a value was taken from: the kind of a record, the SHA-256 of its file and a line.
#[derive(Clone, Copy)]
pub(super) struct Source<'a> {
    pub(super) kind: &'static str,
    pub(super) digest: &'a str,
    pub(super) line: usize,
}

impl fmt::Display for Source<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.kind, self.digest, self.line)
    }
}

/// A value with its source; none for a member that no record states.
pub(super) type Stated<'a> = Option<(&'a str, Source<'a>)>;

/// One ground of a host for an entry: the reason's word, `reported`, `reported-stale` or
/// `startable`, the host and the line of the host's record that states it.
pub(super) struct Ground<'a> {
    pub(super) reason: &'static str,
    pub(super) host: &'a str,
    pub(super) source: Source<'a>,
}

/// One entry: the output whose digest it lists, with the set the build record binds to it,
/// and its grounds of hosts in their order.
pub(super) struct Entry<'a> {
    pub(super) output: &'a Output<'a>,
    pub(super) grounds: Vec<Ground<'a>>,
}

/// What a descriptor states.
pub(super) struct Descriptor<'a> {
    /// The SHA-256 of the build record's file.
    pub(super) record: &'a str,
    pub(super) id: (&'a str, Source<'a>),
    pub(super) configuration: Stated<'a>,
    pub(super) policy: Stated<'a>,
    pub(super) colors: Stated<'a>,
    /// The entry of the target, the build's `kestrike-owner`.
    pub(super) target: Entry<'a>,
    /// The entries behind the target's, in the rising order of their digests.
    pub(super) further: Vec<Entry<'a>>,
}

/// The text of `descriptor` (DESCRIPTOR-FORM).
pub(super) fn text(descriptor: &Descriptor<'_>) -> String {
    let bound = |output: &Output<'_>| Source {
        kind: "build-record",
        digest: descriptor.record,
        line: output.line,
    };
    let target = descriptor.target.output;
    let (id, from) = descriptor.id;
    let mut text = format!("release-descriptor=1\nid={id} source={from}\n");
    text.push_str(&format!(
        "target-sha256={} source={}\n",
        target.own,
        bound(target)
    ));
    let further = [
        ("configuration-sha256", descriptor.configuration),
        ("policy", descriptor.policy),
        ("color-order", descriptor.colors),
    ];
    for (key, stated) in further {
        match stated {
            Some((value, from)) => text.push_str(&format!("{key}={value} source={from}\n")),
            None => text.push_str(&format!("{key} source=none\n")),
        }
    }
    text.push_str(&format!("entries={}\n", descriptor.further.len() + 1));
    for sentence in SENTENCES {
        text.push_str(sentence);
        text.push('\n');
    }
    let entries = [&descriptor.target].into_iter().chain(&descriptor.further);
    for (at, Entry { output, grounds }) in entries.enumerate() {
        let Output {
            name,
            own,
            printer,
            print,
            rows,
            ..
        } = output;
        let from = bound(output);
        let first = at == 0;
        text.push_str(&format!(
            "entry={own} output={name} printer={printer} set-printed-by={print} source={from} \
             grounds={} rows={}\n",
            grounds.len() + usize::from(first),
            rows.matches('\n').count()
        ));
        if first {
            text.push_str(&format!("ground=target source={from}\n"));
        }
        for Ground {
            reason,
            host,
            source,
        } in grounds
        {
            text.push_str(&format!("ground={reason} host={host} source={source}\n"));
        }
        text.push_str(&format!("format-set=1\nexecutable-sha256={own}\n{rows}"));
    }
    text.push_str("end-release-descriptor=1\n");
    text
}

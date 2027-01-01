//! The reader of one release's text, the file whose SHA-256 a decision states as `release-sha256`.
//! `release_text` of `crates/kestrike/src/failover/rollout/decision.rs` writes the text, each line
//! ended by a line feed:
//!
//! ```text
//! wave-release=1
//! release=41
//! target=<64 lowercase hexadecimal digits>
//! configuration=<64>
//! policy=3
//! colors=2,5
//! format-set=1
//! executable-sha256=<64>
//! family=<name> reads=<low>-<high> writes=<low>-<high>
//! ```
//!
//! ONE-PRINT: [`Release::read`] prints the release that it read, each format set with a row for each
//! family in the order of `Family::ALL` and the sets ascending by digest, and takes the file only where
//! the print holds the same bytes. So one comparison refuses a second spelling of a number, another
//! order of lines, rows or sets, a family that is absent, unknown or listed twice, and bytes behind the
//! last row.
//!
//! The tools crate does not depend on the cache crate, so the print stands here a second time. The list
//! of the families and the bound of the colors do not: [`Schema::read`] takes them from the sources
//! that declare them, in the checkout that the run judges.

use std::collections::BTreeMap;
use std::path::Path;

use crate::gameday::{FILE_LIMIT, FleetBounds};
use crate::hit_gate::{self, Form, Refusal};
use crate::measure::sha256::is_hex;
use crate::python::hexdigest;
use crate::text::{Text, text};

/// The source that declares the families of a format set.
const FAMILIES: &str = "crates/kestrike/src/failover/rollout/formats.rs";

/// The source of `release_text`, and a committed text of it, which a refusal names.
const WRITER: &str = "crates/kestrike/src/failover/rollout/decision.rs";
const EXAMPLE: &str = "crates/kestrike/src/failover/wave_decision_examples/release.txt";

/// What the gate's sources declare of a release.
pub struct Schema {
    /// The names of `Family::ALL`, in its order.
    families: Vec<String>,
    /// `MAX_HOSTS`, the most colors that the gate takes in a release's order.
    colors: usize,
}

impl Schema {
    /// The declarations of the checkout at `root`.
    ///
    /// # Errors
    ///
    /// The refusal of a source that does not read, and a fault for one that declares the list or the
    /// bound in another form than the one read here.
    pub fn read(root: &Path) -> Result<Self, Refusal> {
        let what = Text::from("the source of the format families");
        let source = hit_gate::read_file(&root.join(FAMILIES), Form::Text, &what, None)?;
        let listed = std::str::from_utf8(&source).ok().and_then(|source| {
            let (_, list) = source.split_once("pub const ALL: [Self; Self::COUNT] = [")?;
            let (list, _) = list.split_once("];")?;
            let names = (list.split(',').map(str::trim)).filter(|name| !name.is_empty());
            let name = |name: &str| name.strip_prefix("Self::").map(str::to_owned);
            names.map(name).collect::<Option<Vec<_>>>()
        });
        let families = listed.ok_or_else(|| {
            Refusal::fault(text!(FAMILIES, " declares no list ALL of its families"))
        })?;
        let bounds = FleetBounds::new(root, FILE_LIMIT)
            .ok_or_else(|| Refusal::fault(Text::from("the checkout's path holds a NUL byte")))?;
        let colors = (bounds.fleet_bound("hosts"))
            .map_err(|refusal| Refusal::fault(refusal.message().clone()))?;
        Ok(Self {
            families,
            colors: usize::try_from(colors).unwrap_or(usize::MAX),
        })
    }
}

/// What a decision states of a release, and the colors that the release orders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub id: u64,
    /// The SHA-256 of the executable that a wave restarts a host's owner on.
    pub target: String,
    pub colors: Vec<u16>,
    /// The SHA-256 of the whole text.
    pub sha256: String,
}

/// A row's family with its reads and its writes. `FormatSet::new` refuses writes that run high to low
/// or hold a version outside the reads, so no release has such a row.
fn row(line: &str) -> Option<(&str, [u32; 4])> {
    let (family, ranges) = line.strip_prefix("family=")?.split_once(" reads=")?;
    let (reads, writes) = ranges.split_once(" writes=")?;
    let range = |range: &str| {
        let (low, high) = range.split_once('-')?;
        Some((low.parse::<u32>().ok()?, high.parse::<u32>().ok()?))
    };
    let ((low, high), (least, most)) = (range(reads)?, range(writes)?);
    (low <= least && least <= most && most <= high).then_some((family, [low, high, least, most]))
}

impl Release {
    /// The release that the file `what` with the bytes `data` holds (ONE-PRINT).
    ///
    /// # Errors
    ///
    /// The refusal of bytes that are no release's print over the families of `schema`, and of an order
    /// that names a color twice or more colors than the gate takes.
    pub fn read(data: &[u8], what: &str, schema: &Schema) -> Result<Self, Refusal> {
        let read = (std::str::from_utf8(data).ok()).and_then(|text| Self::printed(text, schema));
        let Some((release, _)) = read.filter(|(_, printed)| printed.as_bytes() == data) else {
            return Err(Refusal::refused(text!(
                "the ",
                what,
                " is not the text that release_text of ",
                WRITER,
                " gives for a release, each format set with the ",
                schema.families.len(),
                " families of ",
                FAMILIES,
                " in their order; ",
                EXAMPLE,
                " is such a text"
            )));
        };
        let colors = &release.colors;
        let most = schema.colors;
        if colors.len() > most || (1..colors.len()).any(|at| colors[..at].contains(&colors[at])) {
            return Err(Refusal::refused(text!(
                "the ",
                what,
                " orders a color twice, or more than ",
                most,
                " colors: the gate refuses either"
            )));
        }
        Ok(release)
    }

    /// The release that `text` states, and its print. Each line is found by its place and its key, and
    /// what `text` holds beside that is in no print.
    fn printed(text: &str, schema: &Schema) -> Option<(Self, String)> {
        let mut blocks = text.split("format-set=1\n");
        let mut head = blocks.next()?.lines();
        let mut value = |key: &str| head.next()?.strip_prefix(key);
        value("wave-release=1")?;
        let id: u64 = value("release=")?.parse().ok()?;
        let target = value("target=").filter(|digest| is_hex(digest))?;
        let configuration = value("configuration=").filter(|digest| is_hex(digest))?;
        let policy: u32 = value("policy=")?.parse().ok()?;
        let listed = value("colors=")?.split(',').map(|color| color.parse().ok());
        let colors: Vec<u16> = listed.collect::<Option<_>>()?;
        let mut sets = BTreeMap::new();
        for block in blocks {
            let (build, rows) = block.strip_prefix("executable-sha256=")?.split_once('\n')?;
            let rows: BTreeMap<_, _> = rows.lines().map(row).collect::<Option<_>>()?;
            sets.insert(Some(build).filter(|build| is_hex(build))?, rows);
        }
        let order: Vec<String> = colors.iter().map(u16::to_string).collect();
        let mut printed = format!(
            "wave-release=1\nrelease={id}\ntarget={target}\nconfiguration={configuration}\n\
             policy={policy}\ncolors={}\n",
            order.join(",")
        );
        for (build, rows) in &sets {
            printed.push_str(&format!("format-set=1\nexecutable-sha256={build}\n"));
            for family in &schema.families {
                let [low, high, least, most] = rows.get(family.as_str())?;
                printed.push_str(&format!(
                    "family={family} reads={low}-{high} writes={least}-{most}\n"
                ));
            }
        }
        let release = Self {
            id,
            target: target.to_owned(),
            colors,
            sha256: hexdigest(text.as_bytes()),
        };
        Some((release, printed))
    }
}

#[cfg(test)]
#[path = "release_tests.rs"]
mod tests;

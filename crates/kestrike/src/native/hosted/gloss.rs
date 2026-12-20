//! The gloss of a start's refusal: one line, in the words of the command line and of the host, for each
//! refusal that a slip of the words or a state of the host reaches.
//!
//! Invariant owned by this module:
//!
//! - GLOSS-ADDS: a gloss is a line of its own behind the line that holds the refusal's typed text. It
//!   changes no record, no status and no other line, and a refusal this module has no words for gets
//!   none, so a reader of the typed text loses nothing. A gloss states what the start read, the refused
//!   word, the file or the host's count, and decides nothing: the refusal is its stage's.

use std::convert::Infallible;

use super::super::bringup::StartError;
use super::super::dataplane::DataplaneError;
use super::{Free, KINDS, Kind, Start, kilobytes};
use crate::bind::MappingsError;
use crate::storage::{
    ArenaFailure, BufferConfigError, IO_UNIT, InitError, InitPhase, OsCode, PoolKind, Region,
};

/// The name `--pool` takes for `kind`.
fn named(kind: PoolKind) -> &'static str {
    let named = KINDS.iter().find(|(_, named)| *named == kind);
    named.map_or("a pool", |(name, _)| name)
}

/// The gloss of `--pool` words that give the arena no valid configuration, for a page of `page` kB.
/// `None` for a refusal no `--pool` word reaches: a start's words name one node and at least one pool.
fn pools(refused: &BufferConfigError, page: u64) -> Option<String> {
    Some(match refused {
        BufferConfigError::DuplicateKind(kind) => {
            format!("--pool names {} more than once", named(*kind))
        }
        BufferConfigError::ZeroCount(kind) => format!("--pool {} asks for 0 buffers", named(*kind)),
        BufferConfigError::ZeroBufferLen(kind) => {
            format!("--pool {} asks for buffers of 0 bytes", named(*kind))
        }
        BufferConfigError::MisalignedBufferLen { kind, buffer_len } => format!(
            "--pool {} asks for buffers of {buffer_len} bytes, and a buffer's bytes are a power of two, at least {IO_UNIT}, that divides the page of {page}kB",
            named(*kind)
        ),
        BufferConfigError::BackingOverflow | BufferConfigError::BackingTooLarge { .. } => {
            "the --pool words ask for more bytes than one mapping holds".to_owned()
        }
        BufferConfigError::EmptyNodeMask | BufferConfigError::NoPools => return None,
    })
}

/// The gloss of `error`, the refusal of a `kind` start of `words` whose first count read `first`.
/// `None` for a refusal this module has no words for, and for a `start-fail` that failed at its stations,
/// which is the end that step is run for.
pub(crate) fn gloss(
    kind: Kind,
    words: &Start,
    first: Option<&Free>,
    error: &StartError<Infallible>,
) -> Option<String> {
    let page = kilobytes(words.page);
    let mappings = &words.mappings;
    Some(match error {
        StartError::Inventory(DataplaneError::Inventory("boot")) => format!(
            "{mappings:?}: {}; a start takes the bind of this boot alone",
            MappingsError::Boot
        ),
        StartError::Inventory(DataplaneError::Inventory("instance")) => format!(
            "{mappings:?}: {}; a start takes a bind made on this host alone",
            MappingsError::Instance
        ),
        StartError::Config(refused) => pools(refused, page)?,
        StartError::Arena(ArenaFailure {
            error:
                InitError::Os {
                    phase: InitPhase::Map | InitPhase::Populate,
                    region: Region::Buffers,
                    code: OsCode(libc::ENOMEM),
                },
            ..
        }) => {
            let asked = words.backing()?;
            let shown = match first.and_then(|first| first.get(&page)) {
                Some(free) => format!("the host showed {free} free ahead of the arena's stage"),
                None => "the host's count ahead of the arena's stage is unread".to_owned(),
            };
            format!("the --pool words back the arena with {asked} pages of {page}kB, and {shown}")
        }
        StartError::Stations(DataplaneError::Peer(address)) if kind == Kind::Serve => format!(
            "--peer {address} has no next hop in {mappings:?}; a bind records one for each --peer word of its own"
        ),
        _ => return None,
    })
}

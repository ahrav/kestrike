//! A coverage page kept as a small fenced tip record beside one body that alternates between two slot records.
//!
//! The tip holds the page's fence, its saturation flag, the body it names and the entries added since that body
//! was written. A coverage write commits by one compare-and-swap of the tip, and a fence writes the tip alone. A
//! tip whose entries would pass `tip_bytes` is folded: the tenure writes the named body's entries, the tip's and
//! the new ones into the slot the tip does not name, then swaps the tip to name that slot with no entries of its
//! own. Every write is a create or an exact-version compare-and-swap, the two writes of the store contract. The
//! module upholds:
//!
//! - TIP-DECIDES: a page's entries are those of the body its tip names and the tip's own. A slot's value joins a
//!   page only through a committed tip that names its generation, its length and its checksum.
//! - FENCE-BEFORE-USE, on the tip as the coverage module states it for a page: a tenure adopts a page from the
//!   acknowledged success of its own write that set its fence on the tip, and reads the named body behind that
//!   write. A tip read under a later session withdraws the tenure.
//! - CARRY-FORWARD: a tip write of an earlier tenure commits ahead of a successor's fence, whose read then
//!   carries it, or fails its version condition.
//! - NAMED-BODY-STANDS: no write replaces the body that the store's tip names. A tenure writes only the slot its
//!   own tip does not name, by an exact-version write over a value it read or wrote, and a slot counts as placed
//!   only on that write's acknowledged commit, behind which no earlier write of the tenure to the slot can
//!   commit. The store's tip names another slot than a tenure's own only behind a later tenure's fold, whose
//!   slot write changed that slot's version and whose slot value, read under a later session, withdraws the
//!   earlier tenure.
//! - ONE-UNSETTLED: behind a tip write with no acknowledged outcome the tenure sends the same write again where
//!   a read shows the version that the write expects, or adopts the write from a read that shows its value at a
//!   later version, ahead of every other write of the page. So a fold's swap that may still commit names a slot
//!   value that no later write of the tenure replaced.
//! - ACK-ON-COMMIT: [`TipPages::cover`] answers [`Progress::Done`] only on the acknowledged success of its own
//!   tip write whose page holds the entries.
//! - PAGE-CAP, as the coverage module states it, on the body: a fold whose body would pass `body_bytes` writes
//!   the tip saturated, with no body and no entries.
//!
//! The pages keep each entry as it was given: they merge no intervals of one key and hold no interval bound, and
//! they write through the store alone, with no watermark of a store client.

use std::num::NonZeroU16;

use super::super::record::Crc32c;
use super::super::store::{Key, Outcome, Store, Version, Write};
use super::coverage::{
    ENTRY_LEN, Entry, Progress, Withdraw, decode_entries, encode_entries, page_of,
};
use crate::net::ownership::Shard;

#[cfg(test)]
mod tests;

const TIP_TAG: &[u8; 4] = b"TIP1";
const BODY_TAG: &[u8; 4] = b"BDY1";
/// A tip's bytes ahead of its entries: the tag, the fence, the saturation flag, and the named body's slot,
/// generation, length and checksum.
pub(crate) const TIP_FIXED: usize = 4 + 8 + 1 + 1 + 8 + 4 + 4;
/// A body's bytes ahead of its entries: the tag, the session that wrote it and its generation.
pub(crate) const BODY_FIXED: usize = 4 + 8 + 8;
/// The slot byte of a tip that names no body.
const NO_BODY: u8 = 0xFF;

/// The body a tip names: the slot that holds it, its generation, and the length and the crc32c of its entry
/// bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Named {
    slot: u8,
    generation: u64,
    len: u32,
    crc: u32,
}

/// A tip record's value. A saturated tip names no body and holds no entries.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Tip {
    fence: u64,
    saturated: bool,
    body: Option<Named>,
    entries: Vec<u8>,
}

impl Tip {
    fn encode(&self) -> Vec<u8> {
        let named = self.body.unwrap_or(Named {
            slot: NO_BODY,
            generation: 0,
            len: 0,
            crc: 0,
        });
        let mut out = Vec::with_capacity(TIP_FIXED + self.entries.len());
        out.extend_from_slice(TIP_TAG);
        out.extend(self.fence.to_be_bytes());
        out.push(u8::from(self.saturated));
        out.push(named.slot);
        out.extend(named.generation.to_be_bytes());
        out.extend(named.len.to_be_bytes());
        out.extend(named.crc.to_be_bytes());
        out.extend_from_slice(&self.entries);
        out
    }

    /// The tip `bytes` encode, or `None` for another tag, a flag or a slot outside its values, a named body
    /// beside a set saturation flag, or entry bytes that are no whole entries.
    fn decode(bytes: &[u8]) -> Option<Self> {
        let (fixed, entries) = bytes.split_first_chunk::<TIP_FIXED>()?;
        let (tag, rest) = fixed.split_first_chunk::<4>()?;
        let (fence, rest) = rest.split_first_chunk::<8>()?;
        let (&[flag, slot], rest) = rest.split_first_chunk::<2>()?;
        let (generation, rest) = rest.split_first_chunk::<8>()?;
        let (len, crc) = rest.split_first_chunk::<4>()?;
        let named = Named {
            slot,
            generation: u64::from_be_bytes(*generation),
            len: u32::from_be_bytes(*len),
            crc: u32::from_be_bytes(crc.try_into().ok()?),
        };
        let body = match slot {
            NO_BODY => None,
            0 | 1 => Some(named),
            _ => return None,
        };
        let whole = tag == TIP_TAG && flag <= 1 && entries.len().is_multiple_of(ENTRY_LEN);
        let saturated = flag == 1;
        let bare = body.is_none() && entries.is_empty();
        (whole && (!saturated || bare)).then(|| Self {
            fence: u64::from_be_bytes(*fence),
            saturated,
            body,
            entries: entries.to_vec(),
        })
    }
}

/// A slot record's value: the body of `generation` that the tenure of `session` wrote.
fn body_value(session: u64, generation: u64, entries: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(BODY_FIXED + entries.len());
    out.extend_from_slice(BODY_TAG);
    out.extend(session.to_be_bytes());
    out.extend(generation.to_be_bytes());
    out.extend_from_slice(entries);
    out
}

/// The session, the generation and the entry bytes of a slot record's value, or `None` for another tag or entry
/// bytes that are no whole entries.
fn body_parts(value: &[u8]) -> Option<(u64, u64, &[u8])> {
    let (fixed, entries) = value.split_first_chunk::<BODY_FIXED>()?;
    let (tag, rest) = fixed.split_first_chunk::<4>()?;
    let (session, generation) = rest.split_first_chunk::<8>()?;
    let generation = u64::from_be_bytes(generation.try_into().ok()?);
    let whole = tag == BODY_TAG && entries.len().is_multiple_of(ENTRY_LEN);
    whole.then_some((u64::from_be_bytes(*session), generation, entries))
}

/// A tip write the tenure sent: the version it expects, its value, and the entry bytes of the page's body behind
/// it where the write names another body than the tip it replaces, or none.
#[derive(Debug, Clone)]
struct Sent {
    expect: Version,
    tip: Tip,
    body: Option<Vec<u8>>,
}

/// What the tenure holds of one fenced page.
#[derive(Debug, Clone)]
struct Page {
    /// The tip's version and value, from the tenure's acknowledged write or from a read that showed the value of
    /// the tenure's one unsettled write.
    version: Version,
    tip: Tip,
    /// The entry bytes of the body `tip` names, empty where it names none.
    body: Vec<u8>,
    /// Each slot's version behind the tenure's read of the named body or its acknowledged write of the slot:
    /// `None` while the tenure holds no version of the slot, `Some(None)` for a slot it read absent.
    slots: [Option<Option<Version>>; 2],
    /// The tip write with no acknowledged outcome, which ONE-UNSETTLED settles ahead of every other write.
    unsettled: Option<Sent>,
}

/// One tenure's hold on a shard's tip pages.
#[derive(Debug)]
pub(crate) struct TipPages {
    shard: Shard,
    pages: NonZeroU16,
    /// The tenure's session, which it writes as each tip's fence and into each body it writes.
    own: u64,
    /// The most bytes of an encoded tip; a write that would pass them folds the tip into the body.
    tip_bytes: usize,
    /// The most bytes of a slot record's value; a fold that would pass them saturates the page.
    body_bytes: usize,
    crc: Crc32c,
    known: Vec<Option<Page>>,
    withdrawn: Option<Withdraw>,
}

impl TipPages {
    /// The tip pages of `shard`'s `pages` pages under the tenure of session `own`, with tips of at most
    /// `tip_bytes` and bodies of at most `body_bytes`. Page `p`'s tip is the store's page `p` and its two slots
    /// are the store's pages `pages + 2p` and `pages + 2p + 1`, so a caller gives `body_bytes` at or under the
    /// store's limit for those keys. `None` where three records a page pass the page numbers a key holds, a tip
    /// or a body holds no entry, or a body's length passes the tip's field for it.
    pub(crate) fn new(
        shard: Shard,
        pages: NonZeroU16,
        own: u64,
        (tip_bytes, body_bytes): (usize, usize),
    ) -> Option<Self> {
        let keyed = u32::from(pages.get()) * 3 <= u32::from(u16::MAX) + 1;
        let holds = tip_bytes >= TIP_FIXED + ENTRY_LEN && body_bytes >= BODY_FIXED + ENTRY_LEN;
        (keyed && holds && u32::try_from(body_bytes).is_ok()).then(|| Self {
            shard,
            pages,
            own,
            tip_bytes,
            body_bytes,
            crc: Crc32c::detect(),
            known: vec![None; usize::from(pages.get())],
            withdrawn: None,
        })
    }

    fn tip_key(&self, page: u16) -> Key {
        Key::Page(self.shard, page)
    }

    fn slot_key(&self, page: u16, slot: u8) -> Key {
        Key::Page(self.shard, self.pages.get() + 2 * page + u16::from(slot))
    }

    /// Latches `cause`: every later step of the tenure returns it.
    fn withdraw<T>(&mut self, cause: Withdraw) -> Result<T, Withdraw> {
        self.withdrawn = Some(cause);
        Err(cause)
    }

    fn held(&mut self, page: u16) -> &mut Page {
        (self.known[usize::from(page)].as_mut())
            .expect("a step reaches a page behind its fence alone")
    }

    /// Whether `named` names the body of `generation` whose entry bytes are `entries`.
    fn names(&self, named: Named, generation: u64, entries: &[u8]) -> bool {
        generation == named.generation
            && entries.len() == named.len as usize
            && self.crc.checksum(entries) == named.crc
    }

    /// Whether every page is fenced and the tenure stands.
    pub(crate) fn complete(&self) -> bool {
        self.withdrawn.is_none() && self.known.iter().all(Option::is_some)
    }

    /// The entries of the fenced page `page`, its body's and then its tip's, or `None` for a page that is
    /// unfenced or saturated, or behind a withdrawal.
    pub(crate) fn entries(&self, page: u16) -> Option<Vec<Entry>> {
        let held = self.known.get(usize::from(page))?.as_ref()?;
        let stands = self.withdrawn.is_none() && !held.tip.saturated;
        let bytes = [&held.body[..], &held.tip.entries].concat();
        stands.then(|| decode_entries(&bytes)).flatten()
    }

    /// Fences `page`: reads its tip, writes it under the tenure's session, and on that write's acknowledged
    /// commit reads the body the tip names and adopts the page. A tip that shows the tenure's own session comes
    /// from its own write whose reply was lost, and is written again. A step that ends at an unavailable read or
    /// at a write with no acknowledged commit adopts nothing, and the caller repeats it.
    ///
    /// # Errors
    ///
    /// [`Withdraw::NoPage`] for a page at or past the count, unlatched. Latched: [`Withdraw::NewerFence`] for a
    /// tip or the named body's slot under a later session, and [`Withdraw::Malformed`] for a tip that does not
    /// decode or a named body that its slot does not hold.
    pub(crate) fn fence<S: Store>(
        &mut self,
        store: &mut S,
        page: u16,
    ) -> Result<Progress, Withdraw> {
        if let Some(cause) = self.withdrawn {
            return Err(cause);
        }
        let Some(known) = self.known.get(usize::from(page)) else {
            return Err(Withdraw::NoPage { page });
        };
        if known.is_some() {
            return Ok(Progress::Done);
        }
        let key = self.tip_key(page);
        let Ok(read) = store.read(&key) else {
            return Ok(Progress::Unresolved);
        };
        let (write, tip) = match read {
            None => {
                let tip = Tip {
                    fence: self.own,
                    saturated: false,
                    body: None,
                    entries: Vec::new(),
                };
                (Write::Create(tip.encode()), tip)
            }
            Some(item) => {
                let Some(tip) = Tip::decode(&item.value) else {
                    return self.withdraw(Withdraw::Malformed { page });
                };
                if tip.fence > self.own {
                    let fence = tip.fence;
                    return self.withdraw(Withdraw::NewerFence { page, fence });
                }
                let tip = Tip {
                    fence: self.own,
                    ..tip
                };
                let (expect, value) = (item.version, tip.encode());
                (Write::Exact { expect, value }, tip)
            }
        };
        let Outcome::Committed(version) = store.write(&key, &write) else {
            return Ok(Progress::Unresolved);
        };
        let mut slots = [None; 2];
        let mut body = Vec::new();
        if let Some(named) = tip.body {
            let Ok(read) = store.read(&self.slot_key(page, named.slot)) else {
                return Ok(Progress::Unresolved);
            };
            let shown =
                (read.as_ref()).and_then(|item| Some((item.version, body_parts(&item.value)?)));
            let Some((version, (session, generation, entries))) = shown else {
                return self.withdraw(Withdraw::Malformed { page });
            };
            if session > self.own {
                return self.withdraw(Withdraw::NewerFence {
                    page,
                    fence: session,
                });
            }
            if !self.names(named, generation, entries) {
                return self.withdraw(Withdraw::Malformed { page });
            }
            slots[usize::from(named.slot)] = Some(Some(version));
            body = entries.to_vec();
        }
        self.known[usize::from(page)] = Some(Page {
            version,
            tip,
            body,
            slots,
            unsettled: None,
        });
        Ok(Progress::Done)
    }

    /// Adopts the tip write `sent` as the page's tip at `version`.
    fn adopt(&mut self, page: u16, version: Version, sent: Sent) {
        let held = self.held(page);
        held.version = version;
        held.tip = sent.tip;
        if let Some(body) = sent.body {
            held.body = body;
        }
        held.unsettled = None;
    }

    /// Sends the tip write `sent` of `page` and answers whether its commit was acknowledged, which adopts it.
    /// Every other outcome leaves the write unsettled.
    fn send<S: Store>(&mut self, store: &mut S, page: u16, sent: Sent) -> bool {
        let (expect, value) = (sent.expect, sent.tip.encode());
        match store.write(&self.tip_key(page), &Write::Exact { expect, value }) {
            Outcome::Committed(version) => {
                self.adopt(page, version, sent);
                true
            }
            _ => {
                self.held(page).unsettled = Some(sent);
                false
            }
        }
    }

    /// Settles the page's unsettled tip write (ONE-UNSETTLED) and answers whether none is left. The version
    /// decides ahead of the value: a write that confirms the tip's value reads alike before its commit and
    /// behind it.
    ///
    /// # Errors
    ///
    /// Latched: [`Withdraw::NewerFence`] for a tip under a later session, and [`Withdraw::Malformed`] for a tip
    /// that is absent, does not decode, or holds neither the write's value nor the version it expects.
    fn settle<S: Store>(&mut self, store: &mut S, page: u16) -> Result<bool, Withdraw> {
        let Some(sent) = self.held(page).unsettled.take() else {
            return Ok(true);
        };
        let Ok(read) = store.read(&self.tip_key(page)) else {
            self.held(page).unsettled = Some(sent);
            return Ok(false);
        };
        let shown =
            (read.as_ref()).and_then(|item| Some((item.version, Tip::decode(&item.value)?)));
        let Some((version, tip)) = shown else {
            return self.withdraw(Withdraw::Malformed { page });
        };
        if tip.fence > self.own {
            let fence = tip.fence;
            return self.withdraw(Withdraw::NewerFence { page, fence });
        }
        if version == sent.expect {
            return Ok(self.send(store, page, sent));
        }
        if tip != sent.tip {
            return self.withdraw(Withdraw::Malformed { page });
        }
        self.adopt(page, version, sent);
        Ok(true)
    }

    /// Writes `body` into the slot `named` names, under the tenure's session, and answers whether that write's
    /// commit was acknowledged (NAMED-BODY-STANDS). Where the tenure holds no version of the slot, it reads the
    /// slot first. A write with no acknowledged commit leaves the tenure with no version of the slot.
    ///
    /// # Errors
    ///
    /// Latched: [`Withdraw::NewerFence`] for a slot value under a later session, and [`Withdraw::Malformed`]
    /// for a slot value that is no body.
    fn place<S: Store>(
        &mut self,
        store: &mut S,
        page: u16,
        named: Named,
        body: &[u8],
    ) -> Result<bool, Withdraw> {
        let key = self.slot_key(page, named.slot);
        let at = usize::from(named.slot);
        let version = match self.held(page).slots[at] {
            Some(version) => version,
            None => {
                let Ok(read) = store.read(&key) else {
                    return Ok(false);
                };
                let shown = read
                    .as_ref()
                    .map(|item| (item.version, body_parts(&item.value)));
                match shown {
                    None => None,
                    Some((_, None)) => return self.withdraw(Withdraw::Malformed { page }),
                    Some((_, Some((fence, ..)))) if fence > self.own => {
                        return self.withdraw(Withdraw::NewerFence { page, fence });
                    }
                    Some((version, Some(_))) => Some(version),
                }
            }
        };
        let value = body_value(self.own, named.generation, body);
        let write = match version {
            None => Write::Create(value),
            Some(expect) => Write::Exact { expect, value },
        };
        let placed = match store.write(&key, &write) {
            Outcome::Committed(version) => Some(Some(version)),
            _ => None,
        };
        self.held(page).slots[at] = placed;
        Ok(placed.is_some())
    }

    /// The tip that takes the entry bytes `fresh` into the page `held`, with the page's body behind it where the
    /// tip names another than `held`'s. A tip within `tip_bytes` takes `fresh` itself. Past them a fold moves the
    /// body's entries, the tip's and `fresh` into the slot the tip does not name, at the next generation, and a
    /// fold whose body would pass `body_bytes` gives the saturated tip (PAGE-CAP).
    fn grown(&self, held: &Page, fresh: &[u8]) -> (Tip, Option<Vec<u8>>) {
        let tip = &held.tip;
        if tip.saturated {
            return (tip.clone(), None);
        }
        let bare = Tip {
            fence: self.own,
            saturated: false,
            body: None,
            entries: Vec::new(),
        };
        if TIP_FIXED + tip.entries.len() + fresh.len() <= self.tip_bytes {
            let (body, entries) = (tip.body, [&tip.entries[..], fresh].concat());
            return (
                Tip {
                    body,
                    entries,
                    ..bare
                },
                None,
            );
        }
        let body = [&held.body[..], &tip.entries, fresh].concat();
        if BODY_FIXED + body.len() > self.body_bytes {
            let saturated = true;
            return (Tip { saturated, ..bare }, Some(Vec::new()));
        }
        let named = Named {
            slot: tip.body.map_or(0, |named| 1 - named.slot),
            generation: tip.body.map_or(1, |named| named.generation + 1),
            len: u32::try_from(body.len()).expect("`new` holds a body's bytes to the tip's field"),
            crc: self.crc.checksum(&body),
        };
        let body = (Some(named), Some(body));
        (
            Tip {
                body: body.0,
                ..bare
            },
            body.1,
        )
    }

    /// The encoded entries of `entries` that the page `held` does not hold yet, each once.
    fn fresh(held: &Page, entries: &[Entry]) -> Vec<u8> {
        let mut fresh = Vec::new();
        for entry in entries {
            let encoded = encode_entries(std::slice::from_ref(entry));
            let holds = |bytes: &[u8]| {
                let (chunks, _) = bytes.as_chunks::<ENTRY_LEN>();
                chunks.iter().any(|chunk| chunk[..] == encoded[..])
            };
            if !(holds(&held.tip.entries) || holds(&held.body) || holds(&fresh)) {
                fresh.extend_from_slice(&encoded);
            }
        }
        fresh
    }

    /// Covers `entries`, which lie on one page: writes the page's tip with those the page does not hold, or
    /// folds the tip where it would pass `tip_bytes`, and answers [`Progress::Done`] on that tip write's
    /// acknowledged commit (ACK-ON-COMMIT). A page that holds them all, or is saturated, is confirmed by a tip
    /// write of its value. A step that ends at an unfenced page, an unavailable read or a write with no
    /// acknowledged commit answers [`Progress::Unresolved`], and the caller repeats it with the same entries.
    ///
    /// # Errors
    ///
    /// The latched withdrawal: [`Withdraw::NewerFence`] for a tip or a slot value under a later session, and
    /// [`Withdraw::Malformed`] as [`TipPages::settle`] and [`TipPages::place`] state it.
    pub(crate) fn cover<S: Store>(
        &mut self,
        store: &mut S,
        entries: &[Entry],
    ) -> Result<Progress, Withdraw> {
        if let Some(cause) = self.withdrawn {
            return Err(cause);
        }
        let Some((first, _)) = entries.first() else {
            return Ok(Progress::Done);
        };
        let page = page_of(first, self.pages);
        debug_assert!(
            entries
                .iter()
                .all(|(key, _)| page_of(key, self.pages) == page)
        );
        if self.known[usize::from(page)].is_none() || !self.settle(store, page)? {
            return Ok(Progress::Unresolved);
        }
        let held = self.held(page);
        let fresh = match held.tip.saturated {
            true => Vec::new(),
            false => Self::fresh(held, entries),
        };
        let expect = held.version;
        let held = (self.known[usize::from(page)].as_ref()).expect("the page is fenced");
        let (tip, body) = self.grown(held, &fresh);
        if let (Some(named), Some(body)) = (tip.body, body.as_deref())
            && !self.place(store, page, named, body)?
        {
            return Ok(Progress::Unresolved);
        }
        match self.send(store, page, Sent { expect, tip, body }) {
            true => Ok(Progress::Done),
            false => Ok(Progress::Unresolved),
        }
    }
}

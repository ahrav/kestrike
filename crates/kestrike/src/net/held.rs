use std::collections::VecDeque;
use std::ops::Range;

use super::PeerId;
use super::owner::INVALIDATIONS;
use super::serve::Asker;
use crate::storage::page_coverage::Entry;

const NONE: u16 = u16::MAX;

const REPEATED_KEYS: usize = 64;

const _: () = assert!(INVALIDATIONS <= NONE as usize);

pub(super) struct Pair {
    pub(super) entry: Entry,
    pub(super) asker: Option<Asker>,
    pub(super) repeats: bool,
    /// The position of the REMOVE record whose durable block an unremoved pair waits for behind its removal.
    record: Option<u64>,
    next: u16,
}

/// What a pair waits for ahead of its page write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Awaits {
    /// Nothing: its removal is done, and the page value that ends the pair excludes what the removal ended.
    Nothing,
    /// Its removal.
    Removal,
    /// The durable block of its removal's REMOVE record, at this position.
    Record(u64),
}

#[derive(Clone, Copy)]
struct Chain {
    first: u16,
    last: u16,
}

impl Chain {
    const EMPTY: Self = Self {
        first: NONE,
        last: NONE,
    };

    fn push(&mut self, pairs: &mut [Pair], place: u16) {
        pairs[usize::from(place)].next = NONE;
        match self.last {
            NONE => self.first = place,
            last => pairs[usize::from(last)].next = place,
        }
        self.last = place;
    }

    fn pop(&mut self, pairs: &[Pair]) -> Option<u16> {
        let place = self.first;
        if place == NONE {
            return None;
        }
        self.first = pairs[usize::from(place)].next;
        if self.first == NONE {
            self.last = NONE;
        }
        Some(place)
    }
}

fn run_in(pairs: &[(u16, u16)], page: u16) -> Range<usize> {
    let from = pairs.partition_point(|&(on, _)| on < page);
    let len = pairs[from..].partition_point(|&(on, _)| on == page);
    from..from + len
}

/// Each held INVALIDATE pair occupies one place until the owner releases it.
pub(super) struct HeldPairs {
    pairs: Vec<Pair>,
    free: Chain,
    /// `on_pages` stores `(page, place)` pairs in two regions: a writable prefix and a suffix of `unremoved` pairs that
    /// await their removal or, behind it, the durable block of its REMOVE record. Each region groups pairs by page in
    /// held order.
    on_pages: Vec<(u16, u16)>,
    unremoved: usize,
    /// `(page, count)` of each page write in flight, which carries the first `count` pairs of its page.
    flights: Vec<(u16, u16)>,
    carried: Vec<Entry>,
    keys: Vec<(u64, u16)>,
    ended: VecDeque<u16>,
    kept: Box<[Chain]>,
    keeps: Box<[u64]>,
    kept_len: usize,
}

impl HeldPairs {
    pub(super) fn new(peers: u16) -> Self {
        let peers = usize::from(peers);
        Self {
            pairs: Vec::with_capacity(INVALIDATIONS),
            free: Chain::EMPTY,
            on_pages: Vec::with_capacity(INVALIDATIONS),
            unremoved: 0,
            flights: Vec::with_capacity(INVALIDATIONS),
            carried: Vec::with_capacity(INVALIDATIONS),
            keys: Vec::with_capacity(INVALIDATIONS),
            ended: VecDeque::with_capacity(INVALIDATIONS),
            kept: vec![Chain::EMPTY; peers].into_boxed_slice(),
            keeps: vec![0; peers.div_ceil(64)].into_boxed_slice(),
            kept_len: 0,
        }
    }

    pub(super) fn charge(peers: usize) -> Option<usize> {
        let place = size_of::<Pair>()
            + 2 * size_of::<(u16, u16)>()
            + size_of::<Entry>()
            + size_of::<(u64, u16)>()
            + size_of::<u16>();
        (INVALIDATIONS * place)
            .checked_add(peers.checked_mul(size_of::<Chain>())?)?
            .checked_add(peers.div_ceil(64).checked_mul(size_of::<u64>())?)
    }

    pub(super) fn waiting(&self) -> usize {
        self.writable().len()
    }

    pub(super) fn len(&self) -> usize {
        self.on_pages.len() + self.ended.len() + self.kept_len
    }

    #[inline]
    pub(super) fn covers(&self) -> bool {
        !self.writable().is_empty() || !self.flights.is_empty()
    }

    #[inline]
    pub(super) fn unremoved(&self) -> usize {
        self.unremoved
    }

    fn writable(&self) -> &[(u16, u16)] {
        &self.on_pages[..self.on_pages.len() - self.unremoved]
    }

    fn run(&self, page: u16) -> Range<usize> {
        run_in(self.writable(), page)
    }

    fn unremoved_run(&self, page: u16) -> Range<usize> {
        let from = self.writable().len();
        let run = run_in(&self.on_pages[from..], page);
        from + run.start..from + run.end
    }

    pub(super) fn find(&self, page: u16, matches: impl Fn(&Pair) -> bool) -> Option<usize> {
        (self.run(page))
            .chain(self.unremoved_run(page))
            .find(|&at| matches(&self.pairs[usize::from(self.on_pages[at].1)]))
    }

    pub(super) fn at(&mut self, at: usize) -> &mut Pair {
        &mut self.pairs[usize::from(self.on_pages[at].1)]
    }

    pub(super) fn hold(
        &mut self,
        page: u16,
        entry: Entry,
        asker: Option<Asker>,
        twin: Option<usize>,
        awaits: Awaits,
    ) {
        let record = match awaits {
            Awaits::Record(position) => Some(position),
            Awaits::Nothing | Awaits::Removal => None,
        };
        let place = self.place(entry, asker, twin.is_some(), record);
        let removed = awaits == Awaits::Nothing;
        let removed = twin.map_or(removed, |twin| twin < self.writable().len());
        let run = match removed {
            true => self.run(page),
            false => self.unremoved_run(page),
        };
        let at = twin.map_or(run.end, |twin| twin + 1);
        if let Some(twin) = twin
            && removed
            && let Some(flight) = self.flight_of(page)
            && twin - run.start < usize::from(self.flights[flight].1)
        {
            self.flights[flight].1 += 1;
        }
        self.on_pages.insert(at, (page, place));
        self.unremoved += usize::from(!removed);
    }

    /// `unremoved_at` returns the entry of the unremoved pair at `at` and the length of its group: that pair and the
    /// repeats behind it.
    pub(super) fn unremoved_at(&self, at: usize) -> Option<(Entry, usize)> {
        let pair = |&(_, place): &(u16, u16)| &self.pairs[usize::from(place)];
        let (first, behind) = self.on_pages[self.writable().len() + at..].split_first()?;
        let repeats = behind.iter().take_while(|on| pair(on).repeats).count();
        Some((pair(first).entry, 1 + repeats))
    }

    /// The position of the REMOVE record whose durable block the unremoved pair at `at` waits for behind its removal;
    /// `None` while the pair awaits the removal itself.
    pub(super) fn record_at(&self, at: usize) -> Option<u64> {
        let (_, place) = self.on_pages[self.writable().len() + at];
        self.pairs[usize::from(place)].record
    }

    /// The unremoved pair at `at`, whose removal is done, waits from here on for the durable block of the REMOVE
    /// record at `position`.
    pub(super) fn await_record(&mut self, at: usize, position: u64) {
        let (_, place) = self.on_pages[self.writable().len() + at];
        self.pairs[usize::from(place)].record = Some(position);
    }

    /// `end_unremoved` moves the group of `count` unremoved pairs at `at` to the writable prefix when `removed` is
    /// `true`, where it waits for no record, and frees their places otherwise.
    pub(super) fn end_unremoved(&mut self, (at, count): (usize, usize), removed: bool) {
        let from = self.writable().len() + at;
        if removed {
            let (page, place) = self.on_pages[from];
            self.pairs[usize::from(place)].record = None;
            let to = self.run(page).end;
            self.on_pages[to..from + count].rotate_right(count);
        } else {
            for (_, place) in self.on_pages.drain(from..from + count) {
                self.free.push(&mut self.pairs, place);
            }
        }
        self.unremoved -= count;
    }

    fn place(
        &mut self,
        entry: Entry,
        asker: Option<Asker>,
        repeats: bool,
        record: Option<u64>,
    ) -> u16 {
        let pair = Pair {
            entry,
            asker,
            repeats,
            record,
            next: NONE,
        };
        if let Some(place) = self.free.pop(&self.pairs) {
            self.pairs[usize::from(place)] = pair;
            return place;
        }
        assert!(self.pairs.len() < INVALIDATIONS, "a free place");
        self.pairs.push(pair);
        (self.pairs.len() - 1) as u16
    }

    fn flight_of(&self, page: u16) -> Option<usize> {
        self.flights.iter().position(|&(flying, _)| flying == page)
    }

    pub(super) fn flying(&self, page: u16) -> bool {
        self.flight_of(page).is_some()
    }

    pub(super) fn next_page(&self, after: Option<u16>, waiting: &[u16]) -> Option<u16> {
        let pairs = self.writable();
        let mut from = after.map_or(0, |after| pairs.partition_point(|&(on, _)| on <= after));
        loop {
            let &(page, _) = pairs.get(from)?;
            if !self.flying(page) && !waiting.contains(&page) {
                return Some(page);
            }
            from += pairs[from..].partition_point(|&(on, _)| on == page);
        }
    }

    fn write_of(&mut self, page: u16) -> Range<usize> {
        let run = self.run(page);
        if run.len() <= REPEATED_KEYS {
            return run;
        }
        let pair = |at: usize| &self.pairs[usize::from(self.on_pages[at].1)];
        let key = |at: usize| u64::from_le_bytes(*pair(at).entry.0.first_chunk().expect("8 bytes"));
        self.keys.clear();
        (self.keys).extend(
            (run.clone())
                .filter(|&at| !pair(at).repeats)
                .map(|at| (key(at), at as u16)),
        );
        self.keys.sort_unstable();
        let mut later = 0;
        for at in 1..self.keys.len() {
            if self.keys[at].0 == self.keys[at - 1].0 {
                self.keys[later] = self.keys[at];
                later += 1;
            }
        }
        if later <= REPEATED_KEYS {
            return run;
        }
        let (_, &mut (_, end), _) =
            self.keys[..later].select_nth_unstable_by_key(REPEATED_KEYS, |&(_, at)| at);
        run.start..usize::from(end)
    }

    pub(super) fn carry(&mut self, page: u16) -> (&[Entry], usize) {
        let run = self.write_of(page);
        let count = run.len();
        let pairs = (self.on_pages[run].iter()).map(|&(_, place)| &self.pairs[usize::from(place)]);
        self.carried.clear();
        (self.carried).extend(pairs.filter(|pair| !pair.repeats).map(|pair| pair.entry));
        (&self.carried, count)
    }

    pub(super) fn fly(&mut self, page: u16, count: usize) {
        self.flights.push((page, count as u16));
    }

    pub(super) fn land(&mut self, page: u16) {
        if let Some(flight) = self.flight_of(page) {
            self.flights.remove(flight);
        }
    }

    pub(super) fn land_all(&mut self) {
        self.flights.clear();
    }

    pub(super) fn commit(&mut self, page: u16, all: bool) {
        let Some(flight) = self.flight_of(page) else {
            return;
        };
        let (_, count) = self.flights.remove(flight);
        let run = self.run(page);
        let end = if all {
            run.end
        } else {
            run.start + usize::from(count)
        };
        (self.ended).extend(self.on_pages.drain(run.start..end).map(|(_, place)| place));
    }

    #[cfg(test)]
    pub(super) fn owes(&self) -> bool {
        !self.ended.is_empty()
    }

    pub(super) fn next_ended(&mut self) -> Option<(u16, &Pair)> {
        let place = self.ended.pop_front()?;
        Some((place, &self.pairs[usize::from(place)]))
    }

    pub(super) fn release(&mut self, place: u16) {
        self.free.push(&mut self.pairs, place);
    }

    pub(super) fn keep(&mut self, place: u16, peer: PeerId) {
        let peer = usize::from(peer.0);
        self.kept[peer].push(&mut self.pairs, place);
        self.keeps[peer / 64] |= 1 << (peer % 64);
        self.kept_len += 1;
    }

    pub(super) fn keep_repeat(&mut self, asker: Asker, entry: Entry) {
        let place = self.place(entry, Some(asker), true, None);
        self.keep(place, asker.peer);
    }

    pub(super) fn offer(&mut self, mut takes: impl FnMut(Asker, Entry) -> bool) {
        if self.kept_len == 0 {
            return;
        }
        for word in 0..self.keeps.len() {
            let mut peers = self.keeps[word];
            while peers != 0 {
                let bit = peers.trailing_zeros() as usize;
                peers &= peers - 1;
                let chain = &mut self.kept[word * 64 + bit];
                while chain.first != NONE {
                    #[cfg(test)]
                    super::owner_drain_tests::ROWS_ENDED.with(|rows| rows.set(rows.get() + 1));
                    let pair = &self.pairs[usize::from(chain.first)];
                    let asker = pair.asker.expect("a kept pair has its asker");
                    if !takes(asker, pair.entry) {
                        break;
                    }
                    let place = chain.pop(&self.pairs).expect("read above");
                    self.free.push(&mut self.pairs, place);
                    self.kept_len -= 1;
                }
                if chain.first == NONE {
                    self.keeps[word] &= !(1 << bit);
                }
            }
        }
    }

    pub(super) fn retire(&mut self, peer: PeerId) {
        let peer = usize::from(peer.0);
        while let Some(place) = self.kept[peer].pop(&self.pairs) {
            self.free.push(&mut self.pairs, place);
            self.kept_len -= 1;
        }
        self.keeps[peer / 64] &= !(1 << (peer % 64));
    }

    pub(super) fn forget(&mut self, peer: PeerId) {
        for pair in &mut self.pairs {
            if pair.asker.is_some_and(|asker| asker.peer == peer) {
                pair.asker = None;
            }
        }
    }

    /// Frees every pair that waits on a page and returns whether one of them waited for the durable block of its
    /// removal's REMOVE record.
    pub(super) fn drop_waiting(&mut self) -> bool {
        self.unremoved = 0;
        let mut recording = false;
        for (_, place) in self.on_pages.drain(..) {
            recording |= self.pairs[usize::from(place)].record.is_some();
            self.free.push(&mut self.pairs, place);
        }
        recording
    }

    #[cfg(test)]
    pub(super) fn reverse(&mut self, page: u16) -> usize {
        let run = self.run(page);
        self.on_pages[run.clone()].reverse();
        run.len()
    }

    #[cfg(test)]
    pub(super) fn kept(&self) -> Vec<(Asker, Entry)> {
        let mut kept = Vec::new();
        for chain in &self.kept {
            let mut place = chain.first;
            while place != NONE {
                let pair = &self.pairs[usize::from(place)];
                kept.push((pair.asker.expect("a kept pair has its asker"), pair.entry));
                place = pair.next;
            }
        }
        kept
    }
}

//! [`run`] gives each owner a thread, and [`Gate`] releases a phase word to an owner once every owner has said
//! as many words.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::super::cell::phases::{Peer, Ran, Step};
use super::count::MOST;
use crate::storage::CpuSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Range {
    pub(crate) name: String,
    pub(crate) base: u64,
    pub(crate) length: u64,
}

pub(crate) fn apart(ranges: &[Range]) -> Result<(), String> {
    if !(1..=MOST).contains(&ranges.len()) {
        return Err(format!("a drive takes one to {MOST} owners"));
    }
    let mut ends = Vec::with_capacity(ranges.len());
    for range in ranges {
        let end = range.base.checked_add(range.length);
        let Some(end) = end.filter(|_| range.length > 0) else {
            return Err(format!(
                "the range {} is empty or ends past u64::MAX",
                range.name
            ));
        };
        for (other, other_end) in ranges.iter().zip(&ends) {
            if other.name == range.name {
                return Err(format!("two ranges are named {}", range.name));
            }
            if range.base < *other_end && other.base < end {
                let (other, range) = (&other.name, &range.name);
                return Err(format!("the ranges {other} and {range} touch"));
            }
        }
        ends.push(end);
    }
    Ok(())
}

pub(crate) struct Owner<'r> {
    pub(crate) range: Range,
    pub(crate) processor: Option<usize>,
    pub(crate) phases: Box<dyn FnOnce(&mut Step) -> Ran + Send + 'r>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Void {
    Ranges(String),
    Window(&'static str),
    Owner {
        owner: usize,
        range: String,
        what: String,
        unproven: bool,
    },
}

struct Reached {
    said: Vec<usize>,
    ended: Vec<bool>,
    short: Option<usize>,
}

fn locked(all: &Mutex<Reached>) -> MutexGuard<'_, Reached> {
    all.lock().unwrap_or_else(PoisonError::into_inner)
}

struct Gate {
    all: Arc<Mutex<Reached>>,
    owner: usize,
    line: Option<Vec<u8>>,
}

impl Peer for Gate {
    fn say(&mut self, line: Vec<u8>) {
        locked(&self.all).said[self.owner] += 1;
        self.line = Some(line);
    }

    fn look(&mut self, heard: usize) -> Option<usize> {
        let left = self.line.as_ref()?.len().checked_sub(heard)?;
        let mut all = locked(&self.all);
        let mine = all.said[self.owner];
        if all.said.iter().all(|&said| said >= mine) {
            return Some(left);
        }
        let short = (0..all.said.len()).find(|&owner| all.ended[owner] && all.said[owner] < mine);
        match short {
            Some(short) => {
                all.short.get_or_insert(short);
                None
            }
            None => Some(0),
        }
    }
}

struct Ended<'e>(&'e Mutex<Reached>, usize);

const STACK: usize = 16 << 20;

impl Drop for Ended<'_> {
    fn drop(&mut self) {
        locked(self.0).ended[self.1] = true;
    }
}

fn started(owner: Owner<'_>, all: &Arc<Mutex<Reached>>, at: usize) -> Result<Ran, String> {
    let _ended = Ended(all, at);
    let gate = Gate {
        all: all.clone(),
        owner: at,
        line: None,
    };
    // The worker inherits the calling thread's CPU mask before any pinning of the calling thread.
    let mut step = Step::apart(gate).map_err(|error| format!("start: {:?}", error.kind()))?;
    if let Some(cpu) = owner.processor {
        let pinned = CpuSet::from_cpus(&[cpu]).map(|set| set.apply_current());
        match pinned {
            Some(Ok(())) => {}
            Some(Err(error)) => return Err(format!("start: CPU {cpu}: {:?}", error.kind())),
            None => return Err(format!("start: CPU {cpu} is past the affinity mask")),
        }
    }
    Ok((owner.phases)(&mut step))
}

pub(crate) fn run(owners: Vec<Owner<'_>>) -> Result<Vec<Ran>, Void> {
    let ranges: Vec<Range> = owners.iter().map(|owner| owner.range.clone()).collect();
    apart(&ranges).map_err(Void::Ranges)?;
    let all = Arc::new(Mutex::new(Reached {
        said: vec![0; owners.len()],
        ended: vec![false; owners.len()],
        short: None,
    }));
    let ends: Vec<Result<Ran, String>> = std::thread::scope(|scope| {
        let mut threads = Vec::with_capacity(owners.len());
        for (at, owner) in owners.into_iter().enumerate() {
            let all = &all;
            let thread = std::thread::Builder::new();
            let thread = thread.name(format!("owner-{at}")).stack_size(STACK);
            let spawned = thread.spawn_scoped(scope, move || started(owner, all, at));
            threads.push(spawned.map_err(|error| {
                locked(all).ended[at] = true;
                format!("start: {:?}", error.kind())
            }));
        }
        let joined = threads.into_iter().map(|thread| {
            let ended = thread?.join();
            ended.unwrap_or_else(|_| Err("its thread panicked".to_owned()))
        });
        joined.collect()
    });
    let unproven = |end: &Result<Ran, String>| {
        let ran = end.as_ref().ok();
        ran.and_then(|ran| ran.cut.as_ref())
            .is_some_and(|cut| cut.unproven)
    };
    let unproven = ends.iter().any(unproven);
    let cut = |end: &Result<Ran, String>| match end {
        Err(what) => Some(what.clone()),
        Ok(ran) => match (&ran.cut, ran.samples.mismatched()) {
            (Some(cut), _) => Some(cut.what.clone()),
            (None, 0) => None,
            (None, rows) => Some(format!("{rows} mismatched rows")),
        },
    };
    let short = locked(&all).short;
    let failed = |owner: usize| cut(&ends[owner]).map(|what| (owner, what));
    let first = short
        .map(|owner| (owner, cut(&ends[owner])))
        .map(|(owner, what)| {
            (
                owner,
                what.unwrap_or_else(|| "ended a phase short".to_owned()),
            )
        })
        .or_else(|| (0..ends.len()).find_map(failed));
    match first {
        Some((owner, what)) => Err(Void::Owner {
            owner,
            range: ranges[owner].name.clone(),
            what,
            unproven,
        }),
        None => Ok(ends.into_iter().flatten().collect()),
    }
}

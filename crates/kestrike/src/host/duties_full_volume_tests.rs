//! The cases cut power at each round of a serving tenure whose storage evicts, and check what a restart serves.
//!
//! Each tenure runs under maintenance watermarks that keep about ten objects resident among 40 keys. Maintenance
//! evicts on most FILLs, a FILL takes units an evicted object held, and two of three choices of a held key FILL it
//! again. Service returns a retired slot's units once the suffix block that records its removal is durable
//! (EXCLUSION-BEFORE-REUSE of the `storage` module). A tenure ends at 30 acknowledged mutations or at its suffix
//! log's bound, and two earlier tenures fill the volume ahead of the tenure the sweep cuts.
//!
//! The storage evicts on its own, so the ledger of acknowledged mutations gives no exact served set. The marks:
//!
//! - BYTES: a GET returns bytes that no FILL of its key wrote.
//! - VERSION: the served objects fit no single prefix of the ledger.
//! - INTEGRITY: a GET ends in an error.
//! - GHOST: the load installed more objects than answer a GET, so an installed entry names units written over.
//! - LOST: an object the cut tenure's own owner served at the cut's round, whose FILL lies inside the ledger's
//!   durable prefix, reads otherwise behind the restart.
//! - COVERED: an object is served behind an acknowledged covered INVALIDATE.
//! - OPENS: the restart ends short of `Live`.
//! - SECOND: a second tenure behind the restart acknowledges no FILL, or a restart behind it raises a mark above.

use super::*;

pub(super) fn pressed_storage() -> Storage<TestPlatform> {
    changed(|config| {
        config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
            low_units: 55,
            min_free_slots: 4,
            retired_units: 2,
        });
    })
}

fn small_storage() -> Storage<TestPlatform> {
    changed(|config| {
        config.volume.raw_bytes = raw(17, 40);
        config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
            low_units: 6,
            min_free_slots: 4,
            retired_units: 2,
        });
    })
}

/// The judging restart uses [`small_storage`] with maintenance disabled.
fn small_quiet() -> Storage<TestPlatform> {
    changed(|config| config.volume.raw_bytes = raw(17, 40))
}

fn wide_pressed() -> Storage<TestPlatform> {
    wide_changed(|config| {
        config.volume.maintenance = Some(crate::storage::VolumeWatermarks {
            low_units: 200,
            min_free_slots: 52,
            retired_units: 66,
        });
    })
}

fn wide_quiet() -> Storage<TestPlatform> {
    crate::storage::warm_sim::wide_storage()
}

#[derive(Clone, Copy, Debug)]
struct Full {
    name: &'static str,
    /// Each tenure uses `make` to construct its storage.
    make: Make,
    /// The judging restart uses `quiet` to construct storage with maintenance disabled.
    quiet: Make,
    body: usize,
    press: Press,
}

const HEADROOM: Full = Full {
    name: "headroom",
    make: pressed_storage,
    quiet: plain_storage,
    body: 40,
    press: Press {
        keys: 40,
        span: 30,
        replace: true,
        probe: None,
        flush_ns: None,
    },
};

const SMALL: Full = Full {
    name: "small",
    make: small_storage,
    quiet: small_quiet,
    body: 40,
    press: Press {
        keys: 40,
        span: 30,
        replace: true,
        probe: None,
        flush_ns: None,
    },
};

const WIDE: Full = Full {
    name: "wide",
    make: wide_pressed,
    quiet: wide_quiet,
    body: 6000,
    press: Press {
        keys: 40,
        span: 30,
        replace: true,
        probe: None,
        flush_ns: None,
    },
};

fn names(mutation: &Mutation, n: u8) -> bool {
    match mutation {
        Mutation::Fill(of, _) | Mutation::Invalidate(of) => *of == n,
    }
}

/// The index in `history` of the last FILL of object `n` that wrote `bytes`.
fn wrote(history: &[Mutation], n: u8, bytes: &[u8]) -> Option<usize> {
    history.iter().rposition(
        |mutation| matches!(mutation, Mutation::Fill(of, payload) if *of == n && payload == bytes),
    )
}

struct Fit {
    marks: Vec<String>,
    /// `need` is the length of the shortest ledger prefix containing every served object's matching FILL.
    need: usize,
    /// `most` counts ledger entries up to, but excluding, the first mutation after a served object's matching FILL
    /// that names that object.
    most: usize,
    /// `shown` counts GETs that returned bytes.
    shown: usize,
}

/// `fits` judges `served` against `history`, the acknowledged mutations in order, and `pending`, the FILL that
/// awaited publication. `fits` marks VERSION when `need` exceeds `most`.
fn fits(history: &[Mutation], pending: Option<&(u8, Vec<u8>)>, served: &BTreeMap<u8, Got>) -> Fit {
    let mut marks = Vec::new();
    let (mut need, mut most, mut shown) = (0, history.len(), 0);
    let (mut newest, mut oldest) = (0, 0);
    for (&n, got) in served {
        match got {
            Got::Missing => {}
            Got::Other(outcome) => marks.push(format!("INTEGRITY: object {n} ended {outcome}")),
            Got::Bytes(bytes) => {
                shown += 1;
                match wrote(history, n, bytes) {
                    None if pending.is_some_and(|(of, payload)| *of == n && payload == bytes) => {
                        marks.push(format!(
                            "PENDING: object {n} serves the FILL that awaited publication"
                        ));
                    }
                    None => marks.push(format!("BYTES: object {n} serves bytes no FILL wrote")),
                    Some(at) => {
                        if at + 1 > need {
                            (need, newest) = (at + 1, n);
                        }
                        let next = (history[at + 1..].iter())
                            .position(|mutation| names(mutation, n))
                            .map(|next| at + 1 + next);
                        if let Some(next) = next
                            && next < most
                        {
                            (most, oldest) = (next, n);
                        }
                    }
                }
            }
        }
    }
    if need > most {
        marks.push(format!(
            "VERSION: object {oldest} is served as of mutation {most} and object {newest} as of mutation {need}"
        ));
    }
    Fit {
        marks,
        need,
        most,
        shown,
    }
}

/// `lost` marks LOST for each object that `live` holds with its FILL below `durable` in `history` and that `served`
/// answers with bytes that differ from the object's FILL, a miss, or an error.
fn lost(
    history: &[Mutation],
    durable: usize,
    live: &BTreeMap<u8, Got>,
    served: &BTreeMap<u8, Got>,
) -> Vec<String> {
    let mut marks = Vec::new();
    for (&n, got) in live {
        let Got::Bytes(bytes) = got else { continue };
        let Some(at) = wrote(history, n, bytes) else {
            marks.push(format!(
                "LIVE: the cut tenure's owner served object {n} with bytes no FILL wrote"
            ));
            continue;
        };
        if at < durable && served.get(&n) != Some(got) {
            marks.push(format!(
                "LOST: object {n}, live at the cut with its FILL at {at} below the durable prefix {durable}, reads {}",
                match served.get(&n) {
                    Some(Got::Bytes(_)) => "other bytes".to_owned(),
                    Some(Got::Missing) | None => "missing".to_owned(),
                    Some(Got::Other(outcome)) => outcome.clone(),
                }
            ));
        }
    }
    marks
}

#[derive(Default)]
struct Tally {
    lines: Vec<String>,
    cuts: usize,
    marked: usize,
    kinds: BTreeMap<String, usize>,
    warm: usize,
    short: usize,
    seconds: usize,
    covered: usize,
    /// `unacked` counts the covered INVALIDATEs an earlier tenure issued and left unacknowledged at its stop.
    unacked: usize,
    /// `counts` holds [`Left::pressed`] of the uncut tenure.
    counts: [u64; 6],
    /// `sums` totals these quantities across cuts: `[0]` acknowledged mutations past the longest ledger prefix the
    /// served set fits, `[1]` objects served, `[2]` objects the cut tenure's owner served, `[3]` retired slots at
    /// the cut, `[4]` free units at the cut, `[5]` cuts with a retired slot.
    sums: [u64; 6],
    whole: String,
    /// [`Left::pool`] of the uncut tenure.
    pool: Pooled,
}

/// After the judging restart, `second_tenure` runs 40 mutations over `left`, then restarts and judges that restart's
/// answers against the objects `served` holds and the second tenure's ledger.
fn second_tenure(
    full: Full,
    shape: Shape,
    left: &Left,
    served: &BTreeMap<u8, Got>,
    (seed, later): (u64, u64),
) -> Vec<String> {
    let shape = Shape {
        cover: false,
        faults: None,
        ..shape
    };
    let belief: Held = (served.iter())
        .filter_map(|(n, got)| match got {
            Got::Bytes(bytes) => Some((*n, bytes.clone())),
            Got::Missing | Got::Other(_) => None,
        })
        .collect();
    let press = Press {
        span: 40,
        ..full.press
    };
    let (mut choices, mut fills) = (Choices::of(seed), later);
    let volume = (copied_store(&left.store), copied_media(&left.media));
    let next = pressed(press, || {
        made(full.make, || {
            let acquire = match SINGLE.get() {
                Some(_) => Start::Single,
                None => Start::Owner,
            };
            tenure(
                volume,
                &belief,
                &mut choices,
                &mut fills,
                shape,
                &acquire,
                None,
            )
        })
    });
    let next = match next {
        Ok(next) => next,
        Err(failure) => return vec![format!("SECOND: the second tenure failed: {failure}")],
    };
    let mut marks = Vec::new();
    let mut after: Vec<Mutation> = (belief.iter())
        .map(|(n, bytes)| Mutation::Fill(*n, bytes.clone()))
        .collect();
    after.extend(next.acked.iter().cloned());
    if !(next.acked.iter()).any(|mutation| matches!(mutation, Mutation::Fill(..))) {
        marks.push("SECOND: the second tenure acknowledged no FILL".to_owned());
    }
    let reopened = pressed(press, || match SINGLE.get() {
        Some(_) => made(full.quiet, || {
            restart_over(&next.store, &next.media, false, &Start::Single)
        }),
        None => restart_made(&next.store, &next.media, full.quiet),
    });
    match reopened {
        Opened::Live { served, .. } => {
            let fit = fits(&after, None, &served);
            marks.extend(fit.marks.into_iter().map(|mark| format!("SECOND {mark}")));
        }
        other => marks.push(format!(
            "SECOND: the restart behind the second tenure ended {other:?}"
        )),
    }
    marks
}

/// `full_sweep` runs `prior` tenures under `full`, cuts one more tenure at each of its rounds under `cut_seeds`
/// landings, restarts over each cut and judges the restart's answers. For the first landing of each round, `second`
/// runs [`second_tenure`] after the judging restart. `sealed` starts from a volume formatted over a device of
/// one-sector atomic writes.
fn full_sweep(
    full: Full,
    seed: u64,
    prior: usize,
    cut_seeds: u64,
    (second, sealed, shape): (bool, bool, Shape),
) -> Result<Tally, String> {
    let _facts = sealed.then(|| {
        crate::storage::volume_fixture::OneBlock::hold(crate::storage::device::BlockWrite::Sealed)
    });
    let mut choices = Choices::of(seed);
    let mut fills = 0;
    let single = SINGLE.get();
    let (mut base, mut held, acquire) = if sealed || single.is_some() {
        let blank = crate::storage::device::sim::media(crate::storage::volume_fixture::MEDIA);
        let (store, start) = match single {
            Some(attached) => (
                single_reach_tests::single_store(single_reach_tests::reach_of(attached)),
                Start::Single,
            ),
            None => (
                crate::host::duties::capture_tests::fresh_store(),
                Start::Fresh,
            ),
        };
        let volume = (store, blank);
        let first = pressed(full.press, || {
            made(full.make, || {
                tenure(
                    volume,
                    &Held::new(),
                    &mut choices,
                    &mut fills,
                    shape,
                    &start,
                    None,
                )
            })
        })
        .map_err(|failure| format!("the fresh tenure: {failure}"))?;
        let held = state_after(&Held::new(), &first.acked, first.acked.len());
        let table = match single {
            Some(_) => Start::Single,
            None => Start::Table(first.table.0, first.table.1),
        };
        ((first.store, first.media), held, table)
    } else {
        (warm_volume_certified(0), warm_objects(), Start::Owner)
    };
    let mut history: Vec<Mutation> = (held.iter())
        .map(|(n, bytes)| Mutation::Fill(*n, bytes.clone()))
        .collect();
    let reopen = |left: &Left| match &acquire {
        Start::Owner if shape.takeover => pressed(full.press, || {
            replaying(|| taken_over(&left.store, &left.media))
        }),
        Start::Owner => pressed(full.press, || {
            replaying(|| restart_made(&left.store, &left.media, full.quiet))
        }),
        Start::Fresh | Start::Table(..) | Start::Host(..) => {
            let again = Start::Table(left.table.0.clone(), left.table.1);
            pressed(full.press, || {
                made(full.quiet, || {
                    restart_over(&left.store, &left.media, false, &again)
                })
            })
        }
        Start::Single => pressed(full.press, || {
            made(full.quiet, || {
                restart_over(&left.store, &left.media, false, &Start::Single)
            })
        }),
    };
    let run = |base: &(Shared, Media),
               held: &Held,
               choices: &mut Choices,
               fills: &mut u64,
               press: Press,
               cut: Option<(u64, u64)>| {
        let volume = (copied_store(&base.0), copied_media(&base.1));
        pressed(press, || {
            made(full.make, || {
                tenure(volume, held, choices, fills, shape, &acquire, cut)
            })
        })
    };
    let mut covered = Vec::new();
    let mut tally = Tally::default();
    for at in 0..prior {
        let earlier = run(&base, &held, &mut choices, &mut fills, full.press, None)
            .map_err(|failure| format!("prior tenure {at}: {failure}"))?;
        covered.extend(earlier.covers[..earlier.covers_acked].iter().copied());
        tally.unacked += earlier.covers.len() - earlier.covers_acked;
        history.extend(earlier.acked.iter().cloned());
        held = state_after(&held, &earlier.acked, earlier.acked.len());
        base = (earlier.store, earlier.media);
    }
    let again = |choices: &Choices| Choices(choices.0);
    let whole = run(
        &base,
        &held,
        &mut again(&choices),
        &mut { fills },
        full.press,
        None,
    )?;
    tally.counts = whole.pressed;
    tally.pool = whole.pool.clone();
    tally.whole = format!(
        "{} seed {seed} prior {prior}: rounds {}..={} history {} ledger {} publications {} History refusals {} counts {:?} ended {}",
        full.name,
        whole.first,
        whole.rounds,
        history.len(),
        whole.acked.len(),
        whole.publications,
        whole.refused,
        whole.pressed,
        whole.ended,
    );
    for round in whole.first..=whole.rounds {
        let offset = round - whole.first;
        let probe = Press {
            probe: Some(offset),
            ..full.press
        };
        let live = run(
            &base,
            &held,
            &mut again(&choices),
            &mut { fills },
            probe,
            None,
        )
        .ok()
        .and_then(|left| Some((left.live?, left.acked.len())));
        let mut seen = Vec::new();
        for cut_seed in 0..cut_seeds {
            let cut = Some((offset, cut_seed));
            let left = run(
                &base,
                &held,
                &mut again(&choices),
                &mut { fills },
                full.press,
                cut,
            )
            .map_err(|failure| format!("round {round} cut seed {cut_seed}: {failure}"))?;
            if seen.contains(&left.image) {
                continue;
            }
            seen.push(left.image.clone());
            tally.cuts += 1;
            damage(&left);
            let landed: Vec<(u64, u64)> = left.landed.iter().map(|&unit| (unit, 1)).collect();
            let mut all = history.clone();
            all.extend(left.acked.iter().cloned());
            let durable = history.len() + left.durable;
            let mut line = format!(
                "round {round} seed {cut_seed}: waiting [{}] landed [{}] ledger {} durable {} pubs {} History {} counts {:?}",
                regions(&left.waiting),
                regions(&landed),
                all.len(),
                durable,
                left.publications,
                left.refused,
                left.pressed,
            );
            tally.sums[3] += left.pressed[4];
            tally.sums[4] += left.pressed[5];
            tally.sums[5] += u64::from(left.pressed[4] > 0);
            let mut marks = Vec::new();
            match reopen(&left) {
                Opened::Live {
                    reason,
                    installed,
                    served,
                } => {
                    tally.warm += 1;
                    let fit = fits(&all, left.pending.as_ref(), &served);
                    line.push_str(&format!(
                        " -> Live {reason} installed {installed} shown {} need {} most {}",
                        fit.shown, fit.need, fit.most
                    ));
                    tally.sums[0] += (all.len() - fit.most.max(fit.need).min(all.len())) as u64;
                    tally.sums[1] += fit.shown as u64;
                    marks.extend(fit.marks);
                    let failed = served.values().filter(|got| matches!(got, Got::Other(_)));
                    let read = fit.shown + failed.count();
                    if installed
                        .parse::<usize>()
                        .is_ok_and(|installed| installed > read)
                    {
                        marks.push(format!(
                            "GHOST: the load installed {installed} objects and {} answer a GET",
                            fit.shown
                        ));
                    }
                    let acked = &left.covers[..left.covers_acked];
                    for n in covered.iter().chain(acked) {
                        if matches!(served.get(n), Some(Got::Bytes(_))) {
                            marks.push(format!(
                                "COVERED: object {n} is served behind an acknowledged INVALIDATE"
                            ));
                        }
                    }
                    tally.covered += acked.len();
                    for (at, mutation) in left.acked.iter().enumerate() {
                        if let Mutation::Fill(n, _) = mutation
                            && covered.contains(n)
                        {
                            marks.push(format!(
                                "REFILLED: the FILL of object {n} at {at} was acknowledged behind an acknowledged covered INVALIDATE"
                            ));
                        }
                    }
                    match &live {
                        Some((live, ledger)) if *ledger == left.acked.len() => {
                            let alive = live.values().filter(|got| matches!(got, Got::Bytes(_)));
                            let alive = alive.count();
                            tally.sums[2] += alive as u64;
                            line.push_str(&format!(" live {alive}"));
                            marks.extend(lost(&all, durable, live, &served));
                        }
                        Some((_, ledger)) => marks.push(format!(
                            "SKEW: the probed tenure's ledger holds {ledger} mutations"
                        )),
                        None => line.push_str(" live unread"),
                    }
                    if second && !sealed && !shape.takeover && cut_seed == 0 {
                        tally.seconds += 1;
                        let later = (seed ^ round.wrapping_mul(0x9e37), fills + 10_000);
                        marks.extend(second_tenure(full, shape, &left, &served, later));
                    }
                }
                Opened::Short { exit, outcome } => {
                    tally.short += 1;
                    let answer = fallen_made(&left.store, &left.media, full.quiet);
                    line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer}"));
                    marks.push("OPENS: the restart ended short of Live".to_owned());
                    match reopen(&left) {
                        Opened::Live { reason, served, .. } => {
                            let shown = served.values().filter(|got| **got != Got::Missing).count();
                            line.push_str(&format!("; next Live {reason} serving {shown}"));
                        }
                        other => {
                            line.push_str(&format!("; next {other:?}"));
                            marks.push("HELD: the next restart ended short of Live".to_owned());
                        }
                    }
                }
                Opened::Panicked(panic) => {
                    line.push_str(&format!(" -> panicked at {panic}"));
                    marks.push("PANIC: the restart panicked".to_owned());
                }
            }
            if !marks.is_empty() {
                tally.marked += 1;
                for mark in &marks {
                    let kind = mark.split(':').next().unwrap_or("").to_owned();
                    *tally.kinds.entry(kind).or_default() += 1;
                }
                line.push_str(&format!(" MARKS {marks:?}"));
            }
            tally.lines.push(line);
        }
    }
    Ok(tally)
}

/// `full_chain` runs `depth` tenures under `full`, cuts each at a drawn round, and starts each subsequent tenure
/// from the previous cut.
fn full_chain(full: Full, seed: u64, prior: usize, depth: usize) -> Result<Tally, String> {
    let shape = Shape {
        body: full.body,
        ..PLAIN
    };
    let mut choices = Choices::of(seed);
    let mut cuts = Choices::of(seed ^ 0xc0ffee);
    let mut fills = 0;
    let mut held = warm_objects();
    let mut base = warm_volume_certified(0);
    let run = |base: &(Shared, Media),
               held: &Held,
               choices: &mut Choices,
               fills: &mut u64,
               cut: Option<(u64, u64)>| {
        let volume = (copied_store(&base.0), copied_media(&base.1));
        pressed(full.press, || {
            made(full.make, || {
                tenure(volume, held, choices, fills, shape, &Start::Owner, cut)
            })
        })
    };
    for at in 0..prior {
        let earlier = run(&base, &held, &mut choices, &mut fills, None)
            .map_err(|failure| format!("prior tenure {at}: {failure}"))?;
        held = state_after(&held, &earlier.acked, earlier.acked.len());
        base = (earlier.store, earlier.media);
    }
    let mut tally = Tally::default();
    let mut known = false;
    for link in 0..depth {
        let whole = run(&base, &held, &mut Choices(choices.0), &mut { fills }, None)
            .map_err(|failure| format!("link {link}: {failure}"))?;
        let offset = cuts.next(whole.rounds - whole.first + 1);
        let cut = Some((offset, cuts.next(8)));
        let left = run(&base, &held, &mut choices, &mut fills, cut)
            .map_err(|failure| format!("link {link} cut {cut:?}: {failure}"))?;
        tally.cuts += 1;
        let mut all: Vec<Mutation> = (held.iter())
            .map(|(n, bytes)| Mutation::Fill(*n, bytes.clone()))
            .collect();
        all.extend(left.acked.iter().cloned());
        let mut line = format!(
            "link {link} offset {offset}: waiting [{}] ledger {} History {} counts {:?}",
            regions(&left.waiting),
            left.acked.len(),
            left.refused,
            left.pressed,
        );
        let mut marks = Vec::new();
        match pressed(full.press, || {
            restart_made(&left.store, &left.media, full.quiet)
        }) {
            Opened::Live {
                reason,
                installed,
                served,
            } => {
                tally.warm += 1;
                let fit = fits(&all, left.pending.as_ref(), &served);
                line.push_str(&format!(
                    " -> Live {reason} installed {installed} shown {}",
                    fit.shown
                ));
                tally.sums[1] += fit.shown as u64;
                let failed = served.values().filter(|got| matches!(got, Got::Other(_)));
                let read = fit.shown + failed.count();
                if known
                    && installed
                        .parse::<usize>()
                        .is_ok_and(|installed| installed > read)
                {
                    marks.push(format!(
                        "GHOST: the load installed {installed} objects and {} answer a GET",
                        fit.shown
                    ));
                }
                marks.extend(
                    fit.marks
                        .into_iter()
                        .filter(|mark| known || !mark.starts_with("BYTES")),
                );
                held = (served.into_iter())
                    .filter_map(|(n, got)| match got {
                        Got::Bytes(bytes) => Some((n, bytes)),
                        Got::Missing | Got::Other(_) => None,
                    })
                    .collect();
                known = true;
            }
            Opened::Short { exit, outcome } => {
                tally.short += 1;
                let answer = fallen_made(&left.store, &left.media, full.quiet);
                line.push_str(&format!(" -> Short {exit} {outcome}; fallback {answer}"));
                marks.push("OPENS: the restart ended short of Live".to_owned());
                held = Held::new();
            }
            Opened::Panicked(panic) => {
                line.push_str(&format!(" -> panicked at {panic}"));
                marks.push("PANIC: the restart panicked".to_owned());
                held = Held::new();
            }
        }
        if !marks.is_empty() {
            tally.marked += 1;
            for mark in &marks {
                let kind = mark.split(':').next().unwrap_or("").to_owned();
                *tally.kinds.entry(kind).or_default() += 1;
            }
            line.push_str(&format!(" MARKS {marks:?}"));
        }
        tally.lines.push(line);
        base = (left.store, left.media);
    }
    Ok(tally)
}

fn shaped(full: Full) -> Shape {
    Shape {
        body: full.body,
        ..PLAIN
    }
}

/// A suffix block seals when its oldest record reaches five serving turns of age.
const FLUSH_NS: u64 = 5 * STEP_US * 1_000;

fn slow(full: Full) -> Full {
    Full {
        press: Press {
            flush_ns: Some(FLUSH_NS),
            ..full.press
        },
        ..full
    }
}

fn unmarked_full(tally: &Tally) {
    let marked: Vec<&String> = (tally.lines.iter())
        .filter(|line| line.contains("MARKS"))
        .collect();
    assert!(marked.is_empty(), "{}: {marked:#?}", tally.whole);
    assert_eq!(tally.marked, 0, "{}", tally.whole);
    assert!(tally.cuts > 0, "{}: the sweep cut no tenure", tally.whole);
    assert_eq!(
        (tally.warm, tally.short),
        (tally.cuts, 0),
        "{}: each restart opens warm",
        tally.whole
    );
}

fn pressed_through(tally: &Tally) {
    let [gone, _, replaced, ..] = tally.counts;
    assert!(
        gone > 0,
        "{}: an INVALIDATE found its object evicted",
        tally.whole
    );
    assert!(
        replaced > 0,
        "{}: a FILL replaced a held object",
        tally.whole
    );
    assert!(
        tally.sums[5] > 0,
        "{}: a cut fell behind a retired slot",
        tally.whole
    );
    assert!(
        tally.sums[0] > 0,
        "{}: a cut lost an acknowledged mutation",
        tally.whole
    );
}

#[test]
fn a_cut_at_every_round_of_a_tenure_that_evicts_restarts_on_objects_that_read_and_fit_one_prefix() {
    for (full, seed) in [(HEADROOM, 1), (SMALL, 2)] {
        let tally = full_sweep(full, seed, 2, 2, (true, false, shaped(full))).unwrap();
        unmarked_full(&tally);
        pressed_through(&tally);
        assert!(tally.seconds > 0, "{}: a second tenure ran", tally.whole);
    }
}

#[test]
fn a_cut_while_retired_slots_wait_for_a_delta_block_five_turns_away_restarts_on_objects_that_read()
{
    let tally = full_sweep(slow(SMALL), 1, 2, 2, (true, false, shaped(SMALL))).unwrap();
    unmarked_full(&tally);
    pressed_through(&tally);
    let [_, refused, ..] = tally.counts;
    assert!(
        refused > 0,
        "{}: a FILL's reservation was refused",
        tally.whole
    );
}

#[test]
fn a_cut_at_every_round_of_a_tenure_that_evicts_two_unit_bodies_restarts_on_objects_that_read() {
    let tally = full_sweep(WIDE, 1, 2, 2, (true, false, shaped(WIDE))).unwrap();
    unmarked_full(&tally);
    assert!(
        tally.sums[5] > 0,
        "{}: a cut fell behind a retired slot",
        tally.whole
    );
}

#[test]
fn a_cut_at_every_round_of_a_tenure_that_evicts_over_a_sealed_metadata_area_restarts_on_objects_that_read()
 {
    let tally = full_sweep(HEADROOM, 1, 2, 4, (false, true, shaped(HEADROOM))).unwrap();
    unmarked_full(&tally);
    pressed_through(&tally);
}

#[test]
fn a_cut_at_every_round_of_a_single_reach_tenure_that_evicts_restarts_on_objects_that_read() {
    struct Cleared;
    impl Drop for Cleared {
        fn drop(&mut self) {
            SINGLE.set(None);
        }
    }
    for (attached, sealed) in [(false, true), (true, false)] {
        let _cleared = Cleared;
        SINGLE.set(Some(attached));
        let tally = full_sweep(HEADROOM, 1, 2, 2, (true, sealed, shaped(HEADROOM))).unwrap();
        unmarked_full(&tally);
        pressed_through(&tally);
        assert_eq!(
            tally.seconds > 0,
            !sealed,
            "{}: second tenures",
            tally.whole
        );
    }
}

#[test]
fn a_cut_at_every_round_of_a_tenure_that_evicts_keeps_each_acknowledged_covered_invalidate() {
    let shape = Shape {
        cover: true,
        ..shaped(HEADROOM)
    };
    let tally = full_sweep(HEADROOM, 1, 2, 2, (true, false, shape)).unwrap();
    unmarked_full(&tally);
    assert!(
        tally.covered > 0,
        "{}: a cut followed an acknowledged cover",
        tally.whole
    );
}

#[test]
fn a_cut_at_every_round_of_a_tenure_that_evicts_taken_over_by_the_standby_serves_objects_that_read()
{
    let shape = Shape {
        takeover: true,
        ..shaped(HEADROOM)
    };
    let tally = full_sweep(HEADROOM, 1, 2, 2, (false, false, shape)).unwrap();
    unmarked_full(&tally);
    pressed_through(&tally);
}

#[test]
fn chains_of_cut_tenures_that_evict_restart_on_objects_that_read() {
    for full in [SMALL, slow(SMALL)] {
        for seed in 1..=10 {
            let tally = full_chain(full, seed, 2, 8).unwrap();
            let marked: Vec<&String> = (tally.lines.iter())
                .filter(|line| line.contains("MARKS"))
                .collect();
            assert!(marked.is_empty(), "seed {seed}: {marked:#?}");
            assert_eq!(
                (tally.cuts, tally.warm, tally.marked),
                (8, 8, 0),
                "seed {seed}"
            );
        }
    }
}

#[test]
fn control_each_planted_defect_behind_a_cut_of_a_tenure_that_evicts_is_marked() {
    use crate::storage::warm_sim::ReplayPlant;
    let covering = Shape {
        cover: true,
        ..shaped(SMALL)
    };
    let controls = [
        (
            Planted::Replay(ReplayPlant::DropInserts),
            "LOST",
            SMALL,
            shaped(SMALL),
        ),
        (
            Planted::Replay(ReplayPlant::NoExclusion),
            "GHOST",
            SMALL,
            shaped(SMALL),
        ),
        (Planted::Payload, "INTEGRITY", SMALL, shaped(SMALL)),
        (Planted::Pages, "COVERED", slow(SMALL), covering),
    ];
    for (plant, kind, full, shape) in controls {
        let tally = planted(plant, || full_sweep(full, 1, 2, 2, (false, false, shape))).unwrap();
        assert!(
            tally.kinds.get(kind).is_some_and(|&marks| marks > 0),
            "{plant:?}: {} cuts, kinds {:?}, {} covers not acknowledged at an earlier stop",
            tally.cuts,
            tally.kinds,
            tally.unacked,
        );
    }
}

#[test]
fn a_cut_at_every_round_of_a_tenure_that_evicts_and_is_held_at_its_log_s_bound_restarts_on_objects_that_read()
 {
    let full = Full {
        press: Press {
            span: usize::MAX,
            ..SMALL.press
        },
        ..SMALL
    };
    let tally = long(30, || {
        full_sweep(full, 1, 2, 2, (true, false, shaped(full)))
    })
    .expect("the sweep");
    unmarked_full(&tally);
    let pool = &tally.pool;
    assert!(
        pool.refused.0 > 0 && pool.returned > pool.refused.0,
        "{}: {pool:?}",
        tally.whole
    );
    assert!(
        pool.reserves
            .get("RetiredPressure")
            .is_some_and(|refused| *refused > 0),
        "{}: {pool:?}",
        tally.whole
    );
    assert!(tally.seconds > 0, "{}", tally.whole);
}

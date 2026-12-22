use super::*;

fn paced<'w>(stage: &Stage<'w>, bounds: SuffixBounds) -> CaptureDuties<'w> {
    let client = Client::open(stage.store.clone(), MemLog::default()).unwrap();
    Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        Lane::inline(client, stage.storage),
        records(),
        None,
        bounds,
        super::super::tests::periods().with_step(NonZeroU64::new(STEP_US).unwrap()),
    )
}

struct Paced {
    heads: Vec<(u64, u64, u64)>,
    published: u32,
    refused: Vec<FillPublishError>,
}

fn pace(bounds: SuffixBounds, steps: usize) -> Paced {
    let mut heads = Vec::new();
    let mut read = None;
    staged_over(warm_volume_certified(0), |mut stage| {
        let mut duties = paced(&stage, bounds);
        let storage = stage.storage;
        let mut churn = Churn::new();
        let ended = Cell::new(false);
        let mut turns = 0u32;
        let (served, _) = stage.serve_until(
            |_, _, stop| {
                if ended.get() {
                    stop.store(true, Ordering::Release);
                }
            },
            |owner, now| {
                turns += 1;
                assert!(turns < 10_000, "{turns} turns: {heads:?}");
                let at = duties.step_at;
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                if duties.step_at != at {
                    let sampled = storage.with_suffix(|log| (log.head(), log.recorded().end));
                    let (head, reserved) = sampled.unwrap();
                    heads.push((now, head, reserved));
                }
                churn.step(owner, storage, now);
                ended.set(heads.len() > steps);
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        read = Some((churn.published, churn.refused.clone()));
    });
    let (published, refused) = read.unwrap();
    Paced {
        heads,
        published,
        refused,
    }
}

fn stepped(step: u64, margin: u64) -> SuffixBounds {
    SuffixBounds {
        step,
        margin,
        ..bounds()
    }
}

#[test]
fn outside_probe_prints_the_blocks_a_tenure_seals_between_two_store_steps() {
    if std::env::var_os("OUTSIDE_PROBE").is_none() {
        return;
    }
    for (step, margin) in [(2, 1), (4, 2), (8, 3), (16, 8)] {
        let read = pace(stepped(step, margin), 6);
        println!(
            "PACE step={step} margin={margin} published={} refused={} heads={:?}",
            read.published,
            read.refused.len(),
            read.heads
        );
    }
}

fn sealed(read: &Paced) -> Vec<u64> {
    let pairs = read.heads.windows(2);
    pairs.map(|pair| pair[1].1 - pair[0].1).collect()
}

#[test]
fn outside_probe_a_tenure_seals_a_step_of_blocks_between_two_store_steps() {
    let narrow = pace(stepped(2, 1), 6);
    assert_eq!(sealed(&narrow), [2; 6], "{:?}", narrow.heads);
    let ahead = |(_, head, reserved): &(u64, u64, u64)| *reserved == head + 2;
    assert!(narrow.heads.iter().all(ahead), "{:?}", narrow.heads);
    let history = |refused: &FillPublishError| *refused == FillPublishError::History;
    assert!(narrow.refused.iter().all(history), "{:?}", narrow.refused);
    assert!(narrow.refused.len() > narrow.published as usize);
    let four = pace(stepped(4, 2), 4);
    assert_eq!(sealed(&four), [4; 4], "{:?}", four.heads);
    let wide = pace(stepped(8, 3), 3);
    let own = sealed(&wide);
    assert!(own.iter().all(|blocks| (5..8).contains(blocks)), "{own:?}");
    assert_eq!(sealed(&pace(stepped(16, 8), 3)), own);
    assert!(
        wide.published > narrow.published,
        "{} {}",
        wide.published,
        narrow.published
    );
}

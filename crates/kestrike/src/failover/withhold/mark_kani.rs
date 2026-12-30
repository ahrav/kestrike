#[cfg(kani)]
mod verification {
    use super::super::{M_US, P_US, W_US, Withhold};

    const CALLS: usize = 4;

    #[derive(Clone, Copy)]
    enum Call {
        Failed(u64),
        Refresh(u64),
    }

    impl Call {
        fn any() -> Self {
            let time: u64 = kani::any();
            if kani::any() {
                Self::Failed(time)
            } else {
                Self::Refresh(time)
            }
        }

        fn make(self, withhold: &mut Withhold) {
            match self {
                Self::Failed(sent_at) => withhold.failed(sent_at),
                Self::Refresh(at) => withhold.refresh(at),
            }
        }
    }

    #[derive(Clone, Copy)]
    struct Open {
        refreshed: Option<u64>,
        earliest: Option<u64>,
        latest: Option<u64>,
        failures: u8,
    }

    impl Open {
        fn of(calls: &[Option<Call>; CALLS]) -> Self {
            let mut open = Self {
                refreshed: None,
                earliest: None,
                latest: None,
                failures: 0,
            };
            for call in calls {
                if let Some(Call::Refresh(at)) = *call
                    && open.refreshed.is_none_or(|refreshed| at > refreshed)
                {
                    open.refreshed = Some(at);
                }
            }
            for call in calls {
                let Some(Call::Failed(sent_at)) = *call else {
                    continue;
                };
                open.failures += 1;
                if open.refreshed.is_some_and(|refreshed| sent_at <= refreshed) {
                    continue;
                }
                if open.earliest.is_none_or(|earliest| sent_at < earliest) {
                    open.earliest = Some(sent_at);
                }
                if open.latest.is_none_or(|latest| sent_at > latest) {
                    open.latest = Some(sent_at);
                }
            }
            open
        }

        fn holds(&self, calls: &[Option<Call>; CALLS], mark: u64) -> bool {
            let mut held = false;
            for call in calls {
                held |= matches!(*call, Some(Call::Failed(sent_at)) if sent_at == mark);
            }
            held && self.refreshed.is_none_or(|refreshed| mark > refreshed)
        }

        fn withholds(&self, now: u64, peer: Option<u64>) -> bool {
            let (Some(refreshed), Some(earliest), Some(peer)) =
                (self.refreshed, self.earliest, peer)
            else {
                return false;
            };
            let [now, refreshed, earliest, peer] = [now, refreshed, earliest, peer].map(u128::from);
            now > refreshed + u128::from(W_US)
                && peer > earliest + u128::from(M_US)
                && now <= peer + u128::from(P_US)
        }
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn the_mark_is_an_open_failed_read_and_withholds_no_more_than_the_earliest_would() {
        let mut withhold = Withhold::default();
        let peer: Option<u64> = kani::any();
        withhold.peer(peer);
        let mut calls = [None; CALLS];
        for at in 0..CALLS {
            let call = Call::any();
            calls[at] = Some(call);
            call.make(&mut withhold);
            let open = Open::of(&calls);
            assert!(
                withhold.refreshed_at == open.refreshed,
                "the freshness clock is the latest refresh"
            );
            assert!(
                withhold.failed_at.is_some() == open.earliest.is_some(),
                "a mark stands exactly while a failed read is open"
            );
            if let Some(mark) = withhold.failed_at {
                assert!(
                    open.holds(&calls, mark),
                    "the mark is an open failed read's send time"
                );
            }
            if open.failures <= 2 {
                assert!(
                    withhold.failed_at == open.earliest,
                    "over two failed reads the mark is the earliest open one"
                );
            }
            let now: u64 = kani::any();
            let held = withhold.withholds(now);
            assert!(
                !held || open.withholds(now, peer),
                "the mark withholds only where the earliest open failed read would"
            );
            kani::cover!(held, "a mark withholds");
            kani::cover!(
                matches!(call, Call::Refresh(_)) && open.failures == 2 && open.earliest.is_none(),
                "a refresh clears the mark of two failed reads"
            );
            kani::cover!(
                matches!(call, Call::Refresh(_))
                    && open.failures == 2
                    && open.earliest.is_some()
                    && withhold.failed_at == open.latest,
                "a refresh leaves the later of two failed reads"
            );
            kani::cover!(
                withhold.failed_at > open.earliest && !held && open.withholds(now, peer),
                "over three failed reads the mark serves where the earliest open one withholds"
            );
        }
    }

    #[kani::proof]
    #[kani::unwind(5)]
    fn each_planted_mark_differs_from_the_reference() {
        let mut withhold = Withhold::default();
        let mut calls = [None; CALLS];
        for call in calls.iter_mut().take(CALLS - 1) {
            let made = Call::any();
            made.make(&mut withhold);
            *call = Some(made);
        }
        let at: u64 = kani::any();
        calls[CALLS - 1] = Some(Call::Refresh(at));
        let open = Open::of(&calls);
        let mut early = withhold;
        early.refresh(at.wrapping_sub(1));
        let mut single = Withhold {
            latest_failed_at: withhold.failed_at,
            ..withhold
        };
        single.refresh(at);
        kani::cover!(
            early.failed_at == Some(at) && !open.holds(&calls, at),
            "a planted earlier refresh keeps a failed read sent at the refresh as the mark"
        );
        kani::cover!(
            single.failed_at.is_none() && open.earliest.is_some(),
            "a planted single failure time clears the mark while a later failed read is open"
        );
    }
}

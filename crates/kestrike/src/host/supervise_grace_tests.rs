//! The policy constructor at its boundaries (GRACE-SUM): each row gives terms, the wait they name or none, and
//! the constructor's exact answer. The rows on either side of the restart grace state the figure, 60 s, themselves.
//! The backoff of a policy is checked beside it against the doubling written out in 128 bits.

use super::{BACKOFF_CAP_US, BACKOFF_US, PUBLISH_TRIES, Policy, PolicyError, Terms, Wait};
use crate::host::agent::RESTART_GRACE_US;

/// One second.
const S: u64 = 1_000_000;

/// The wait a policy past the grace names in these rows.
const WAIT: Wait = Wait {
    name: "the run-behind bound",
    effect: "the agent reads the owner silent until its successor's first status",
};

/// The rule a constructor that admits a sum past the grace fails.
const GRACE: &str = "a sum one microsecond above the grace is refused";
/// The text of a failing row on another boundary.
const ROW: &str = "the constructor answers as its table states";

/// The working backoff, cap and tries with a run-behind bound and a start bound that bring the sum to `sum_us`,
/// which is 10 s or more.
fn summing(sum_us: u64) -> Terms {
    Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 2 * S,
        start_us: sum_us - BACKOFF_CAP_US - 2 * S,
        tries: PUBLISH_TRIES,
    }
}

/// What a row states of the constructor's answer: the wait the policy keeps, or the error.
type Kept = Result<Option<Wait>, PolicyError>;

/// The constructor's table: the rule a failing row is reported under, the terms, the wait they are given beside,
/// and the constructor's answer.
fn rows() -> Vec<(&'static str, Terms, Option<Wait>, Kept)> {
    const SIXTY_S: u64 = 60_000_000;
    let inside = summing(SIXTY_S);
    let blank = |name, effect| Some(Wait { name, effect });
    vec![
        (ROW, summing(10 * S), None, Ok(None)),
        (ROW, inside, None, Ok(None)),
        (
            GRACE,
            summing(SIXTY_S + 1),
            None,
            Err(PolicyError::PastGrace),
        ),
        (
            GRACE,
            Terms {
                run_behind_us: inside.run_behind_us + 1,
                ..inside
            },
            None,
            Err(PolicyError::PastGrace),
        ),
        (
            GRACE,
            Terms {
                backoff_us: BACKOFF_CAP_US + 1,
                cap_us: BACKOFF_CAP_US + 1,
                ..inside
            },
            None,
            Err(PolicyError::PastGrace),
        ),
        (ROW, summing(SIXTY_S + 1), Some(WAIT), Ok(Some(WAIT))),
        (ROW, summing(10 * S), Some(WAIT), Ok(None)),
        (ROW, inside, Some(WAIT), Ok(None)),
        (
            ROW,
            summing(10 * S),
            blank("", WAIT.effect),
            Err(PolicyError::Unnamed),
        ),
        (
            ROW,
            summing(10 * S),
            blank(WAIT.name, ""),
            Err(PolicyError::Unnamed),
        ),
        (
            ROW,
            Terms {
                run_behind_us: u64::MAX,
                ..inside
            },
            None,
            Err(PolicyError::PastGrace),
        ),
        (
            ROW,
            Terms {
                run_behind_us: u64::MAX,
                start_us: u64::MAX,
                ..inside
            },
            Some(WAIT),
            Ok(Some(WAIT)),
        ),
        (
            ROW,
            Terms {
                backoff_us: 0,
                ..inside
            },
            None,
            Err(PolicyError::ZeroBackoff),
        ),
        (
            ROW,
            Terms {
                backoff_us: 0,
                cap_us: 0,
                ..inside
            },
            Some(WAIT),
            Err(PolicyError::ZeroBackoff),
        ),
        (
            ROW,
            Terms {
                backoff_us: BACKOFF_CAP_US + 1,
                ..inside
            },
            None,
            Err(PolicyError::CapBelowBackoff),
        ),
        (
            ROW,
            Terms {
                backoff_us: BACKOFF_CAP_US,
                ..inside
            },
            None,
            Ok(None),
        ),
        (
            ROW,
            Terms { tries: 0, ..inside },
            None,
            Err(PolicyError::NoTry),
        ),
        (ROW, Terms { tries: 1, ..inside }, None, Ok(None)),
        (
            ROW,
            inside,
            blank("", WAIT.effect),
            Err(PolicyError::Unnamed),
        ),
        (
            ROW,
            summing(SIXTY_S + 1),
            blank(WAIT.name, ""),
            Err(PolicyError::Unnamed),
        ),
        // Rows that break two checks or more answer with the first error in the constructor's order.
        (
            ROW,
            Terms {
                backoff_us: 0,
                tries: 0,
                ..inside
            },
            blank("", ""),
            Err(PolicyError::ZeroBackoff),
        ),
        (
            ROW,
            Terms {
                cap_us: BACKOFF_US - 1,
                tries: 0,
                ..inside
            },
            blank("", ""),
            Err(PolicyError::CapBelowBackoff),
        ),
        (
            ROW,
            Terms {
                tries: 0,
                ..summing(SIXTY_S + 1)
            },
            blank("", ""),
            Err(PolicyError::NoTry),
        ),
        (
            ROW,
            Terms {
                tries: 0,
                ..summing(SIXTY_S + 1)
            },
            None,
            Err(PolicyError::NoTry),
        ),
    ]
}

/// What a constructor answers `terms` and `wait` with: the terms and the wait of its policy, or its error.
type Answer = Result<(Terms, Option<Wait>), PolicyError>;

fn answer(policy: Result<Policy, PolicyError>) -> Answer {
    policy.map(|policy| (policy.terms(), policy.wait()))
}

/// The table over the constructor `new`.
///
/// # Errors
///
/// The rule of the first row `new` answers otherwise.
fn table(
    new: impl Fn(Terms, Option<Wait>) -> Result<Policy, PolicyError>,
) -> Result<(), &'static str> {
    (rows().into_iter()).try_for_each(|(rule, terms, wait, kept)| {
        let stated = kept.map(|kept| (terms, kept));
        (answer(new(terms, wait)) == stated)
            .then_some(())
            .ok_or(rule)
    })
}

/// GRACE-SUM: the constructor admits a sum at the grace and refuses one a microsecond above it, whichever of
/// the three bounds carries the microsecond, and a sum past `u64::MAX`; it admits either beside a named wait.
/// It refuses a zero backoff, a cap below the first backoff, a hand-over of no try and a wait with an empty
/// text. A policy holds the terms it was given, and the wait where the sum passes the grace and none where the
/// sum is inside it.
#[test]
fn the_constructor_holds_the_sum_to_the_grace_unless_the_policy_names_the_wait() {
    for (index, (_, terms, wait, kept)) in rows().into_iter().enumerate() {
        let stated = kept.map(|kept| (terms, kept));
        assert_eq!(answer(Policy::new(terms, wait)), stated, "row {index}");
    }
    assert_eq!(table(Policy::new), Ok(()));
    assert_eq!(RESTART_GRACE_US, 60 * S);
    // The sum a caller reads: the three bounds together, up to the last `u64` and none past it.
    assert_eq!(summing(60 * S).sum_us(), Some(60 * S));
    let last = Terms {
        run_behind_us: u64::MAX - 58 * S,
        ..summing(60 * S)
    };
    assert_eq!(last.sum_us(), Some(u64::MAX));
    let past = Terms {
        start_us: last.start_us + 1,
        ..last
    };
    assert_eq!(past.sum_us(), None);
    // The run-behind bound and the cap alone pass the last `u64`, with no start bound.
    let early = Terms {
        run_behind_us: u64::MAX,
        start_us: 0,
        ..summing(60 * S)
    };
    assert_eq!(early.sum_us(), None);
    // The run-behind bound and the cap together stand at the last `u64`: with no start bound the sum is that
    // value, and one microsecond of start bound passes it.
    let brim = Terms {
        run_behind_us: u64::MAX - BACKOFF_CAP_US,
        start_us: 0,
        ..summing(60 * S)
    };
    assert_eq!(brim.sum_us(), Some(u64::MAX));
    let over = Terms {
        start_us: 1,
        ..brim
    };
    assert_eq!(over.sum_us(), None);
}

/// Control of GRACE-SUM: a planted constructor that sums the cap and the start bound alone admits the terms
/// whose sum stands one microsecond above the grace, and the table fails at that row.
#[test]
fn control_a_constructor_that_sums_the_cap_and_the_start_bound_alone_admits_a_sum_above_the_grace()
{
    let planted = |terms: Terms, wait: Option<Wait>| {
        let short = Terms {
            run_behind_us: 0,
            ..terms
        };
        Policy::new(short, wait).map(|policy| Policy { terms, ..policy })
    };
    assert_eq!(
        table(planted),
        Err("a sum one microsecond above the grace is refused")
    );
}

/// The backoff of every streak is the first backoff doubled once for each end behind the first and held at the
/// cap, computed here in 128 bits: for a first backoff of one microsecond, of three, of the working second and
/// of `u64::MAX`, under a cap of `u64::MAX` and under the working cap where it is no lower.
#[test]
fn the_backoff_doubles_from_its_first_value_and_stands_at_the_cap() {
    for backoff_us in [1, 3, BACKOFF_US, u64::MAX] {
        for cap_us in [u64::MAX, BACKOFF_CAP_US.max(backoff_us)] {
            let terms = Terms {
                backoff_us,
                cap_us,
                ..summing(10 * S)
            };
            let policy = Policy::new(terms, Some(WAIT)).unwrap();
            for streak in (0..=130).chain([u32::MAX - 1, u32::MAX]) {
                // A shift of 64 already passes every cap, so a longer streak reads the same.
                let doublings = streak.saturating_sub(1).min(64);
                let doubled = u128::from(backoff_us) << doublings;
                let stated = doubled.min(u128::from(cap_us));
                assert_eq!(
                    u128::from(policy.backoff_us(streak)),
                    stated,
                    "{backoff_us} to {cap_us} at {streak}"
                );
            }
        }
    }
    let working = Policy::new(summing(60 * S), None).unwrap();
    let seconds = [0, 1, 2, 3, 4, 5, 6].map(|streak| working.backoff_us(streak) / S);
    assert_eq!(seconds, [1, 1, 2, 4, 8, 8, 8]);
}

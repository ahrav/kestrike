//! The policy constructor at its boundaries (GRACE-SUM): each row gives bounds, the wait they name or none, and
//! the constructor's exact answer. The rows on either side of the restart grace state the figure, 60 s, themselves.
//! The backoff of a policy is checked beside it against the doubling written out in 128 bits.

use super::{BACKOFF_CAP_US, BACKOFF_US, Bounds, PUBLISH_TRIES, Policy, PolicyError, Wait};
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
/// which is 8 s or more.
fn summing(sum_us: u64) -> Bounds {
    Bounds {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 2 * S,
        start_us: sum_us - BACKOFF_CAP_US - 2 * S,
        tries: PUBLISH_TRIES,
    }
}

/// The constructor's table: the rule a failing row is reported under, the bounds, the wait, and the error or
/// none.
fn rows() -> Vec<(&'static str, Bounds, Option<Wait>, Option<PolicyError>)> {
    const SIXTY_S: u64 = 60_000_000;
    let inside = summing(SIXTY_S);
    let blank = |name, effect| Some(Wait { name, effect });
    vec![
        (ROW, summing(10 * S), None, None),
        (ROW, inside, None, None),
        (
            GRACE,
            summing(SIXTY_S + 1),
            None,
            Some(PolicyError::PastGrace),
        ),
        (
            GRACE,
            Bounds {
                run_behind_us: inside.run_behind_us + 1,
                ..inside
            },
            None,
            Some(PolicyError::PastGrace),
        ),
        (
            GRACE,
            Bounds {
                backoff_us: BACKOFF_CAP_US + 1,
                cap_us: BACKOFF_CAP_US + 1,
                ..inside
            },
            None,
            Some(PolicyError::PastGrace),
        ),
        (ROW, summing(SIXTY_S + 1), Some(WAIT), None),
        (ROW, summing(10 * S), Some(WAIT), None),
        (
            ROW,
            Bounds {
                run_behind_us: u64::MAX,
                ..inside
            },
            None,
            Some(PolicyError::PastGrace),
        ),
        (
            ROW,
            Bounds {
                run_behind_us: u64::MAX,
                start_us: u64::MAX,
                ..inside
            },
            Some(WAIT),
            None,
        ),
        (
            ROW,
            Bounds {
                backoff_us: 0,
                ..inside
            },
            None,
            Some(PolicyError::ZeroBackoff),
        ),
        (
            ROW,
            Bounds {
                backoff_us: 0,
                cap_us: 0,
                ..inside
            },
            Some(WAIT),
            Some(PolicyError::ZeroBackoff),
        ),
        (
            ROW,
            Bounds {
                backoff_us: BACKOFF_CAP_US + 1,
                ..inside
            },
            None,
            Some(PolicyError::CapBelowBackoff),
        ),
        (
            ROW,
            Bounds {
                backoff_us: BACKOFF_CAP_US,
                ..inside
            },
            None,
            None,
        ),
        (
            ROW,
            Bounds { tries: 0, ..inside },
            None,
            Some(PolicyError::NoTry),
        ),
        (ROW, Bounds { tries: 1, ..inside }, None, None),
        (
            ROW,
            inside,
            blank("", WAIT.effect),
            Some(PolicyError::Unnamed),
        ),
        (
            ROW,
            summing(SIXTY_S + 1),
            blank(WAIT.name, ""),
            Some(PolicyError::Unnamed),
        ),
        // Rows that break two checks or more answer with the first error in the constructor's order.
        (
            ROW,
            Bounds {
                backoff_us: 0,
                tries: 0,
                ..inside
            },
            blank("", ""),
            Some(PolicyError::ZeroBackoff),
        ),
        (
            ROW,
            Bounds {
                cap_us: BACKOFF_US - 1,
                tries: 0,
                ..inside
            },
            blank("", ""),
            Some(PolicyError::CapBelowBackoff),
        ),
        (
            ROW,
            Bounds {
                tries: 0,
                ..summing(SIXTY_S + 1)
            },
            blank("", ""),
            Some(PolicyError::NoTry),
        ),
        (
            ROW,
            Bounds {
                tries: 0,
                ..summing(SIXTY_S + 1)
            },
            None,
            Some(PolicyError::NoTry),
        ),
    ]
}

/// What a constructor answers `bounds` and `wait` with: the bounds and the wait of its policy, or its error.
type Answer = Result<(Bounds, Option<Wait>), PolicyError>;

fn answer(policy: Result<Policy, PolicyError>) -> Answer {
    policy.map(|policy| (policy.bounds(), policy.wait()))
}

/// The table over the constructor `new`.
///
/// # Errors
///
/// The rule of the first row `new` answers otherwise.
fn table(
    new: impl Fn(Bounds, Option<Wait>) -> Result<Policy, PolicyError>,
) -> Result<(), &'static str> {
    (rows().into_iter()).try_for_each(|(rule, bounds, wait, error)| {
        let stated = error.map_or(Ok((bounds, wait)), Err);
        (answer(new(bounds, wait)) == stated)
            .then_some(())
            .ok_or(rule)
    })
}

/// GRACE-SUM: the constructor admits a sum at the grace and refuses one a microsecond above it, whichever of
/// the three bounds carries the microsecond, and a sum past `u64::MAX`; it admits either beside a named wait.
/// It refuses a zero backoff, a cap below the first backoff, a hand-over of no try and a wait with an empty
/// text, and a policy holds the bounds and the wait it was given.
#[test]
fn the_constructor_holds_the_sum_to_the_grace_unless_the_policy_names_the_wait() {
    for (index, (_, bounds, wait, error)) in rows().into_iter().enumerate() {
        let stated = error.map_or(Ok((bounds, wait)), Err);
        assert_eq!(answer(Policy::new(bounds, wait)), stated, "row {index}");
    }
    assert_eq!(table(Policy::new), Ok(()));
    assert_eq!(RESTART_GRACE_US, 60 * S);
}

/// Control of GRACE-SUM: a planted constructor that sums the cap and the start bound alone admits the bounds
/// whose sum stands one microsecond above the grace, and the table fails at that row.
#[test]
fn control_a_constructor_that_sums_the_cap_and_the_start_bound_alone_admits_a_sum_above_the_grace()
{
    let planted = |bounds: Bounds, wait: Option<Wait>| {
        let short = Bounds {
            run_behind_us: 0,
            ..bounds
        };
        Policy::new(short, wait).map(|_| Policy { bounds, wait })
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
            let bounds = Bounds {
                backoff_us,
                cap_us,
                ..summing(10 * S)
            };
            let policy = Policy::new(bounds, Some(WAIT)).unwrap();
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

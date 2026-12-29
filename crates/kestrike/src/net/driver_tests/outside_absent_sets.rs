//! The sets of rules that a service can follow for its markers, each under both orders of a save.

use super::model::{Asks, Keeps, Mark, Order, Rules};

/// The guide's recipe for one key reused, with a marker at version 0 and nothing done for it.
const LETTER: Rules = Rules {
    order: Order::Commit,
    mark: Mark::Zero,
    start: 1,
    counted: false,
    zero: false,
    behindhand: false,
    asks: Asks::Version,
    behind: false,
    forgets: false,
    through: false,
    again: false,
    own: false,
    keeps: Keeps::Nothing,
    blind: false,
    others: 0,
    saves: 4,
};

const UNMARKED: Rules = Rules {
    mark: Mark::Never,
    ..LETTER
};

const ONE: Rules = Rules {
    mark: Mark::One,
    start: 2,
    ..LETTER
};

const ABSENCE: Rules = Rules {
    mark: Mark::Absence,
    start: 2,
    counted: true,
    ..LETTER
};

const COUNT: Rules = Rules {
    mark: Mark::Count,
    asks: Asks::Presence,
    others: 2,
    ..LETTER
};

const NAMED: Rules = Rules {
    mark: Mark::Named,
    others: 2,
    ..LETTER
};

const FROM_ZERO: Rules = Rules {
    zero: true,
    ..LETTER
};

pub(super) fn sets() -> Vec<(&'static str, Rules)> {
    let each = [
        ("no marker", UNMARKED),
        (
            "no marker, rows from 0",
            Rules {
                start: 0,
                ..UNMARKED
            },
        ),
        (
            "no marker, rows from 0, each save purges from 0",
            Rules {
                start: 0,
                zero: true,
                ..UNMARKED
            },
        ),
        (
            "no marker, rows from 1, each fill at 0",
            Rules {
                blind: true,
                ..UNMARKED
            },
        ),
        ("version 0, nothing else", LETTER),
        ("version 1, rows from 1", Rules { start: 1, ..ONE }),
        (
            "one above the row's last version",
            Rules {
                mark: Mark::Next,
                ..LETTER
            },
        ),
        ("version 0, each save purges from 0", FROM_ZERO),
        (
            "version 0, each save purges from 0, the store forgets",
            Rules {
                forgets: true,
                ..FROM_ZERO
            },
        ),
        (
            "version 0, each save purges from 0, one process by the guide",
            Rules {
                behindhand: true,
                ..FROM_ZERO
            },
        ),
        (
            "version 0, each save purges from 0, rows from 0",
            Rules {
                start: 0,
                ..FROM_ZERO
            },
        ),
        ("version 1, rows from 2", ONE),
        (
            "version 1, rows from 2, the store forgets",
            Rules {
                forgets: true,
                ..ONE
            },
        ),
        ("the absence's own version", ABSENCE),
        (
            "the absence's own version, the commit asks for presence alone",
            Rules {
                asks: Asks::Presence,
                ..ABSENCE
            },
        ),
        (
            "the absence's own version, the store forgets",
            Rules {
                forgets: true,
                ..ABSENCE
            },
        ),
        ("the table's count", COUNT),
        (
            "the table's count, a second purge behind the commit",
            Rules {
                behind: true,
                ..COUNT
            },
        ),
        (
            "the table's count, the commit asks for the count",
            Rules {
                asks: Asks::Count,
                ..COUNT
            },
        ),
        (
            "a key of its own at version 1",
            Rules {
                mark: Mark::Own,
                ..LETTER
            },
        ),
        (
            "a key of its own at the absence's version",
            Rules {
                mark: Mark::Own,
                counted: true,
                ..LETTER
            },
        ),
        ("a name over the count of rows made", NAMED),
        (
            "a name over the count of rows made, the commit asks for the count",
            Rules {
                asks: Asks::Count,
                ..NAMED
            },
        ),
        (
            "version 0, the save puts its row",
            Rules {
                through: true,
                ..LETTER
            },
        ),
        (
            "version 0, the reader reads again",
            Rules {
                again: true,
                ..LETTER
            },
        ),
        (
            "version 0, the save puts its row and the reader reads again",
            Rules {
                through: true,
                again: true,
                ..LETTER
            },
        ),
        (
            "version 0, no marker behind a save of the same process",
            Rules {
                own: true,
                ..LETTER
            },
        ),
        (
            "version 0, no marker behind a save of the same process, which puts its row",
            Rules {
                own: true,
                through: true,
                ..LETTER
            },
        ),
        (
            "the store failed, at version 0",
            Rules {
                keeps: Keeps::Failure,
                ..UNMARKED
            },
        ),
        (
            "the store failed, at version 0, each save purges from 0",
            Rules {
                keeps: Keeps::Failure,
                zero: true,
                ..UNMARKED
            },
        ),
        (
            "a stale row at its version",
            Rules {
                keeps: Keeps::Stale,
                ..UNMARKED
            },
        ),
        (
            "a stale row one version higher",
            Rules {
                keeps: Keeps::StaleAbove,
                ..UNMARKED
            },
        ),
    ];
    (each.into_iter())
        .flat_map(|(name, rules)| {
            [Order::Commit, Order::Purge].map(|order| (name, Rules { order, ..rules }))
        })
        .collect()
}

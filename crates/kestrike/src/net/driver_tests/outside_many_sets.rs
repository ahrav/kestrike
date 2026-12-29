use super::model::{Asks, End, First, Named, Number, Order, Reads, Rules, Shows, Skips};

const FOLDER: Rules = Rules {
    order: Order::Commit,
    number: Number::Folder,
    end: End::Below,
    asks: Asks::Number,
    shows: Shows::Every,
    reads: Reads::One,
    skips: Skips::Never,
    kept: false,
    shown: false,
    light: false,
    enters: false,
    first: First::Any,
    named: Named::No,
    behind: false,
    debts: false,
    skew: 0,
    allowed: 0,
    places: [1, 1],
    moves: false,
    both: false,
    ticks: 0,
    others: 0,
    silent: 0,
    saves: 3,
};

const HIGHEST: Rules = Rules {
    number: Number::Highest,
    ..FOLDER
};

const ROW_COMMIT: Rules = Rules {
    number: Number::RowCommit,
    others: 1,
    ..FOLDER
};

const SNAPSHOT: Rules = Rules {
    number: Number::Snapshot,
    others: 1,
    asks: Asks::Row,
    ..FOLDER
};

const CLOCK: Rules = Rules { ticks: 2, ..FOLDER };

const MOVES: Rules = Rules {
    places: [1, 2],
    moves: true,
    ..FOLDER
};

const PAIR: Rules = Rules {
    both: true,
    silent: 1,
    ..MOVES
};

type Set = (&'static str, Rules);

fn before(rules: Rules) -> Rules {
    Rules {
        end: End::Before,
        ..rules
    }
}

fn kept(rules: Rules) -> Rules {
    Rules {
        kept: true,
        ..rules
    }
}

fn of(number: Number, rules: Rules) -> Rules {
    Rules { number, ..rules }
}

fn late(rules: Rules) -> Rules {
    Rules { skew: 1, ..rules }
}

fn numbers() -> Vec<Set> {
    use Number::{
        Ended, FolderClock, FolderClockAbove, FolderCommit, FolderDrawn, ReadClock, RowClock,
        RowDrawn,
    };
    let sum = of(Number::Sum, FOLDER);
    let rows = of(Number::Rows, FOLDER);
    let stamp = of(RowClock, CLOCK);
    let folder_stamp = of(FolderClock, CLOCK);
    let last = of(FolderCommit, ROW_COMMIT);
    let drawn = of(RowDrawn, FOLDER);
    let own = Rules {
        end: End::Own,
        ..HIGHEST
    };
    let ahead = Rules {
        end: End::Read,
        asks: Asks::Row,
        ..FOLDER
    };
    let alone = Rules {
        asks: Asks::Row,
        ..FOLDER
    };
    let absent = |rules: Rules| Rules {
        places: [0; 2],
        ..rules
    };
    vec![
        (
            "highest version, purge through the row's own old version",
            own,
        ),
        (
            "highest version, purge through the list's old number",
            before(HIGHEST),
        ),
        (
            "highest version, purge below the list's new number",
            HIGHEST,
        ),
        (
            "highest version, deleted rows counted, through the old",
            before(kept(HIGHEST)),
        ),
        (
            "highest version, deleted rows counted, below the new",
            kept(HIGHEST),
        ),
        ("sum, through the old", before(sum)),
        ("sum, below the new", sum),
        (
            "sum, deleted rows counted, through the old",
            before(kept(sum)),
        ),
        ("sum, deleted rows counted, below the new", kept(sum)),
        ("count of rows, through the old", before(rows)),
        ("count of rows, below the new", rows),
        ("latest stamp of the rows, through the old", before(stamp)),
        ("latest stamp of the rows, below the new", stamp),
        (
            "latest stamp, deleted rows counted, below the new",
            kept(stamp),
        ),
        (
            "latest stamp, deleted rows counted, skew 1, below the new",
            kept(late(stamp)),
        ),
        ("the list's stamp, through the old", before(folder_stamp)),
        ("the list's stamp, below the new", folder_stamp),
        (
            "the list's stamp, skew 1, through the old",
            before(late(folder_stamp)),
        ),
        (
            "the list's stamp, skew 1, below the new",
            late(folder_stamp),
        ),
        (
            "the list's stamp or its number plus one, skew 1",
            late(of(FolderClockAbove, CLOCK)),
        ),
        ("the reader's clock", of(ReadClock, CLOCK)),
        ("the reader's clock, skew 1", late(of(ReadClock, CLOCK))),
        (
            "the reader's clock, skew 1 allowed for",
            Rules {
                allowed: 1,
                ..late(of(ReadClock, CLOCK))
            },
        ),
        ("the list's count of saves", FOLDER),
        (
            "the list's count of saves, through the number read ahead of the commit",
            ahead,
        ),
        (
            "the list's count of saves, the commit asks for the row alone",
            alone,
        ),
        (
            "highest commit of the rows, through the old",
            before(ROW_COMMIT),
        ),
        ("highest commit of the rows, below the new", ROW_COMMIT),
        (
            "highest commit, deleted rows counted, through the old",
            before(kept(ROW_COMMIT)),
        ),
        (
            "highest commit, deleted rows counted, below the new",
            kept(ROW_COMMIT),
        ),
        ("the list's last commit, through the old", before(last)),
        ("the list's last commit, below the new", last),
        ("the snapshot's commit", SNAPSHOT),
        (
            "the snapshot's commit, and a purge behind the commit",
            Rules {
                behind: true,
                ..SNAPSHOT
            },
        ),
        (
            "the snapshot's commit, the commit asks for it",
            Rules {
                asks: Asks::Number,
                ..SNAPSHOT
            },
        ),
        ("highest sequence number, through the old", before(drawn)),
        ("highest sequence number, below the new", drawn),
        (
            "highest sequence number, deleted rows counted, below the new",
            kept(drawn),
        ),
        (
            "the list's sequence number, through the old",
            before(of(FolderDrawn, FOLDER)),
        ),
        (
            "the list's sequence number, below the new",
            of(FolderDrawn, FOLDER),
        ),
        (
            "a sequence number, the list at the highest up to which all saves ended",
            of(Ended, alone),
        ),
        (
            "no row at first: highest version, deleted rows counted",
            kept(absent(HIGHEST)),
        ),
        ("no row at first: the list's count of saves", absent(FOLDER)),
        ("no row at first: the snapshot's commit", absent(SNAPSHOT)),
    ]
}

fn shows() -> Vec<Set> {
    let newest = Rules {
        shows: Shows::Newest,
        ..FOLDER
    };
    let count = Rules {
        shows: Shows::Count,
        ..FOLDER
    };
    let names = Rules {
        shows: Shows::Names,
        ..FOLDER
    };
    let commit = Rules {
        shows: Shows::Newest,
        ..ROW_COMMIT
    };
    let shown = Rules {
        shown: true,
        ..commit
    };
    let light = |rules: Rules| Rules {
        light: true,
        ..rules
    };
    let itself = light(of(Number::Rows, count));
    vec![
        ("newest: the list's count of saves", newest),
        ("newest: highest commit of the shown rows", shown),
        (
            "newest: highest commit of the shown rows, deleted rows counted",
            kept(shown),
        ),
        (
            "newest: highest commit of every row, deleted rows counted",
            kept(commit),
        ),
        (
            "newest: a hidden row's save skips by its read, the commit asks for the row",
            Rules {
                skips: Skips::Read,
                asks: Asks::Row,
                ..newest
            },
        ),
        (
            "newest: a hidden row's save skips by its read, the commit asks for the number",
            Rules {
                skips: Skips::Read,
                ..newest
            },
        ),
        (
            "newest: a hidden row's save skips by its commit",
            Rules {
                skips: Skips::Commit,
                asks: Asks::Row,
                ..newest
            },
        ),
        (
            "count: the count as its own number, through the old",
            before(itself),
        ),
        ("count: the count as its own number, below the new", itself),
        ("count: the list's count of saves", count),
        (
            "count: a number that makes and deletes alone raise",
            light(count),
        ),
        (
            "names: a number that makes and deletes alone raise",
            light(names),
        ),
        (
            "rows: a number that makes and deletes alone raise",
            light(FOLDER),
        ),
    ]
}

fn moves() -> Vec<Set> {
    let two = |rules: Rules| Rules {
        places: [1, 2],
        moves: true,
        others: 0,
        ..rules
    };
    let sum = of(Number::Sum, FOLDER);
    vec![
        ("moves: the list's count of saves", MOVES),
        (
            "moves: only the list that the row enters is purged",
            Rules {
                enters: true,
                ..MOVES
            },
        ),
        ("moves: highest version", two(HIGHEST)),
        ("moves: sum", two(sum)),
        ("moves: sum, rows that left counted", two(before(kept(sum)))),
        ("moves: highest commit of the rows", two(ROW_COMMIT)),
        (
            "moves: highest commit, rows that left counted",
            two(kept(ROW_COMMIT)),
        ),
        ("moves: the snapshot's commit", two(SNAPSHOT)),
        (
            "moves: a sequence number, all saves up to it ended",
            two(Rules {
                asks: Asks::Row,
                ..of(Number::Ended, FOLDER)
            }),
        ),
    ]
}

fn reads() -> Vec<Set> {
    let by = |reads: Reads, rules: Rules| Rules { reads, ..rules };
    let count = Rules {
        shows: Shows::Count,
        ..FOLDER
    };
    vec![
        (
            "read: the number, then the rows",
            by(Reads::NumberThenRows, FOLDER),
        ),
        (
            "read: the rows, then the number",
            by(Reads::RowsThenNumber, FOLDER),
        ),
        (
            "read: two pages, the number with the first",
            by(Reads::PagesFirst, FOLDER),
        ),
        (
            "read: two pages, the number with the last",
            by(Reads::PagesLast, FOLDER),
        ),
        (
            "read: the number, two pages, the number again",
            by(Reads::PagesTwice, FOLDER),
        ),
        (
            "read: two pages, highest commit of the rows, deleted rows counted",
            by(Reads::PagesFirst, kept(ROW_COMMIT)),
        ),
        (
            "read: the snapshot's commit, then the rows",
            by(Reads::NumberThenRows, SNAPSHOT),
        ),
        (
            "read: the rows, then the snapshot's commit",
            by(Reads::RowsThenNumber, SNAPSHOT),
        ),
        (
            "read: a count of rows, then the list's number",
            by(Reads::RowsThenNumber, count),
        ),
    ]
}

fn named() -> Vec<Set> {
    let named = |named: Named, asks: Asks| Rules {
        named,
        asks,
        ..FOLDER
    };
    vec![
        (
            "named: the list under the number of its own snapshot",
            named(Named::Snapshot, Asks::Number),
        ),
        (
            "named: the list under the number that the get found",
            named(Named::Found, Asks::Number),
        ),
        (
            "named: the commit asks for the row alone",
            named(Named::Snapshot, Asks::Row),
        ),
    ]
}

fn pairs() -> Vec<Set> {
    let alone = Rules { silent: 1, ..MOVES };
    vec![
        ("moves: a process goes silent", alone),
        (
            "moves: a process goes silent, the purge of the list that the row enters first",
            Rules {
                first: First::Entered,
                ..alone
            },
        ),
        (
            "moves: a process goes silent, the purge of the list that the row leaves first",
            Rules {
                first: First::Left,
                ..alone
            },
        ),
        ("pair: nobody goes silent", Rules { silent: 0, ..PAIR }),
        ("pair: a process goes silent", PAIR),
        (
            "pair: a process goes silent, the commit stores what it owes",
            Rules {
                debts: true,
                ..PAIR
            },
        ),
        (
            "pair in one list: a process goes silent",
            Rules {
                places: [1, 1],
                moves: false,
                ..PAIR
            },
        ),
        (
            "pair: a process goes silent, a sequence number, all saves up to it ended",
            Rules {
                asks: Asks::Row,
                ..of(Number::Ended, PAIR)
            },
        ),
    ]
}

pub(super) fn sets() -> Vec<Set> {
    let mut sets: Vec<Set> = Vec::new();
    for (name, rules) in [numbers(), shows(), moves(), reads(), named(), pairs()].concat() {
        let guide = Rules {
            asks: match rules.skips {
                Skips::Read => rules.asks,
                _ => Asks::Row,
            },
            ..rules
        };
        if !rules.behind && sets.iter().all(|(_, other)| *other != guide) {
            sets.push((name, guide));
        }
        let numbered = matches!(rules.number, Number::RowCommit | Number::FolderCommit);
        let commit_alone = rules.end == End::Read
            || rules.debts
            || rules.first != First::Any
            || rules.skips == Skips::Commit
            || rules.number == Number::ReadClock
            || numbered && rules.end == End::Below;
        if !commit_alone {
            let order = Order::Purge;
            sets.push((name, Rules { order, ..rules }));
        }
    }
    sets
}

//! The sets of rules whose rows the result names.

use super::model::{Above, Check, Learn, Number, Raise, Recipe, Rows, Rules, Sweep};

/// A service that follows the guides and does nothing on the day.
pub(super) fn plain(recipe: Recipe, learn: Learn) -> Rules {
    Rules {
        recipe,
        number: Number::Nowhere,
        above: Above::No,
        rows: Rows::Raised,
        sweep: Sweep::None,
        last: false,
        check: Check::No,
        wait: false,
        raise: Raise::Never,
        first: false,
        learn,
        split: false,
        repeats: false,
        saves: 2,
        days: 1,
        ends: true,
    }
}

const LEARNS: [Learn; 3] = [Learn::Stop, Learn::Each, Learn::Store];

/// What a service with one key reused can do, each under a name.
pub(super) fn reused(recipe: Recipe, learn: Learn) -> Vec<(&'static str, Rules)> {
    let plain = plain(recipe, learn);
    let version = Rules {
        number: Number::Version,
        ..plain
    };
    let first = Rules {
        first: true,
        ..version
    };
    vec![
        ("nothing", plain),
        (
            "raise above the purged",
            Rules {
                raise: Raise::Purged,
                ..plain
            },
        ),
        (
            "raise above the handed out",
            Rules {
                raise: Raise::Handed,
                ..plain
            },
        ),
        (
            "number in the name",
            Rules {
                number: Number::Name,
                ..plain
            },
        ),
        ("number in the version", version),
        ("number in the version, first saves purge", first),
        (
            "purge through the highest",
            Rules {
                sweep: Sweep::Highest,
                ..plain
            },
        ),
        (
            "purge through the highest, last",
            Rules {
                sweep: Sweep::Highest,
                last: true,
                ..plain
            },
        ),
        (
            "versions above",
            Rules {
                above: Above::Next,
                ..plain
            },
        ),
        (
            "versions above, purge through the highest",
            Rules {
                above: Above::Next,
                sweep: Sweep::Highest,
                last: true,
                ..plain
            },
        ),
        (
            "number in the version, purge below it",
            Rules {
                sweep: Sweep::Floor,
                ..version
            },
        ),
        (
            "number in the version, purge below it, last",
            Rules {
                sweep: Sweep::Floor,
                last: true,
                ..version
            },
        ),
        (
            "check of the metadata",
            Rules {
                check: Check::Place,
                ..plain
            },
        ),
        (
            "number in the version, check of the metadata",
            Rules {
                check: Check::Place,
                ..version
            },
        ),
        (
            "versions far above",
            Rules {
                above: Above::Far,
                ..plain
            },
        ),
        (
            "versions far above, purge below them early",
            Rules {
                above: Above::Far,
                sweep: Sweep::Highest,
                ..plain
            },
        ),
        (
            "versions far above, purge below them",
            Rules {
                above: Above::Far,
                sweep: Sweep::Highest,
                last: true,
                ..plain
            },
        ),
        (
            "start one too low, purge below it",
            Rules {
                above: Above::Low,
                sweep: Sweep::Highest,
                last: true,
                ..plain
            },
        ),
        (
            "versions far above, purge one too far",
            Rules {
                above: Above::Far,
                sweep: Sweep::Past,
                last: true,
                ..plain
            },
        ),
        (
            "next saves far above, rows kept",
            Rules {
                above: Above::Far,
                rows: Rows::Kept,
                ..plain
            },
        ),
        (
            "next saves far above, rows kept, purge below",
            Rules {
                above: Above::Far,
                rows: Rows::Kept,
                sweep: Sweep::Highest,
                last: true,
                ..plain
            },
        ),
        (
            "next saves far above, rows kept, purge what they read",
            Rules {
                above: Above::Far,
                rows: Rows::Letter,
                ..plain
            },
        ),
        (
            "mark of the number read under",
            Rules {
                check: Check::Read,
                ..plain
            },
        ),
        (
            "versions far above, mark of the number read under",
            Rules {
                above: Above::Far,
                check: Check::Read,
                ..plain
            },
        ),
        (
            "versions above, check of the metadata",
            Rules {
                check: Check::Place,
                above: Above::Next,
                ..plain
            },
        ),
        (
            "wait",
            Rules {
                wait: true,
                ..plain
            },
        ),
        (
            "versions above, wait",
            Rules {
                wait: true,
                above: Above::Next,
                ..plain
            },
        ),
        (
            "versions far above, wait",
            Rules {
                wait: true,
                above: Above::Far,
                ..plain
            },
        ),
        (
            "number in the version, wait",
            Rules {
                wait: true,
                ..version
            },
        ),
    ]
}

/// What a service with a key for each value can do.
pub(super) fn each_value(learn: Learn) -> Vec<(&'static str, Rules)> {
    let named = plain(Recipe::Named, learn);
    vec![
        ("nothing", named),
        (
            "number in the name",
            Rules {
                number: Number::Name,
                ..named
            },
        ),
        (
            "versions above",
            Rules {
                above: Above::Next,
                ..named
            },
        ),
        (
            "versions far above",
            Rules {
                above: Above::Far,
                ..named
            },
        ),
        (
            "mark of the number read under",
            Rules {
                check: Check::Read,
                ..named
            },
        ),
        (
            "purge each name through its version",
            Rules {
                sweep: Sweep::Highest,
                last: true,
                ..named
            },
        ),
        (
            "check of the metadata",
            Rules {
                check: Check::Place,
                ..named
            },
        ),
        (
            "wait",
            Rules {
                wait: true,
                ..named
            },
        ),
        (
            "the name is a digest of the bytes",
            plain(Recipe::Digest, learn),
        ),
    ]
}

/// Every row: the recipe, the rule's name and the set.
pub(super) fn sets() -> Vec<(&'static str, Rules)> {
    let mut sets = Vec::new();
    for learn in LEARNS {
        for recipe in [Recipe::Commit, Recipe::Purge] {
            sets.extend(reused(recipe, learn));
        }
        sets.extend(each_value(learn));
    }
    sets
}

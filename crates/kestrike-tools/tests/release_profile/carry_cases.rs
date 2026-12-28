use std::path::PathBuf;

use kestrike_tools::json::{self, Object, Text, Value};

use super::carry::{Build, Program, carried};
use super::names::Places;
use super::records::{self, recording};
use super::text::{self, Profile, Record};

/// One build's names: the kernel crate under the hash `kernel` and in the unit `unit`, and a crate
/// `krate` of its own under the hash `own`, which instantiates the kernel crate's generic `send`
/// as a local function.
struct Named {
    kernel: &'static str,
    unit: &'static str,
    krate: &'static str,
    own: &'static str,
}

impl Named {
    fn poll(&self) -> String {
        format!("_RNvNtCs{}_8kestrike3net4poll", self.kernel)
    }

    fn local(&self) -> String {
        format!(
            "kestrike.{}-cgu.0;_RNvNtCs{}_8kestrike3net5local",
            self.unit, self.kernel
        )
    }

    fn send(&self) -> String {
        format!(
            "{krate}.{}-cgu.0;_RINvNtCs{}_8kestrike3net4sendhECs{}_{}{krate}",
            self.unit,
            self.kernel,
            self.own,
            self.krate.len(),
            krate = self.krate
        )
    }

    fn other(&self, name: &str) -> String {
        format!("_RNvNtCs{}_8kestrike3net{}{name}", self.kernel, name.len())
    }
}

const ONE: Named = Named {
    kernel: "AAAAAAAAAAA",
    unit: "1111111111111111",
    krate: "one",
    own: "aaaaaaaaaaa",
};
const TWO: Named = Named {
    kernel: "BBBBBBBBBBB",
    unit: "222222222222222",
    krate: "two",
    own: "bbbbbbbbbb",
};
const OWNER: Named = Named {
    kernel: "PPPPPPPPPPP",
    unit: "3333333333333333",
    krate: "owner",
    own: "ppppppppppp",
};
const MEASURE: Named = Named {
    kernel: "QQQQQQQQQQQ",
    unit: "4444444444444444",
    krate: "measure",
    own: "qqqqqqqqqq",
};

/// A function of a dependency, which every build names alike.
const SHARED: &str = "_RNvCsDDDDDDDDDDD_4sha28compress";

/// A generic function of the dependency as the crate with the path `end` instantiates it.
fn copied(end: &str) -> String {
    format!("_RINvCsDDDDDDDDDDD_4sha24copyhE{end}")
}

const DEPENDENCY: &str = "CsDDDDDDDDDDD_4sha2";

fn record(name: String, hash: u64, count: u64) -> Record {
    Record {
        name,
        hash,
        counters: vec![count, 1],
        kinds: Vec::new(),
    }
}

/// `poll` calls `local` through a pointer, so its record names `local` as a call target.
fn polled(named: &Named, count: u64, calls: u64) -> Record {
    Record {
        kinds: vec![(text::CALL_TARGETS, vec![vec![(named.local(), calls)]])],
        ..record(named.poll(), 10, count)
    }
}

fn program(named: &Named, records: Vec<Record>) -> Program {
    Program {
        stated: Object::new(),
        name: named.krate.to_owned(),
        profile: Profile {
            header: vec![":ir".to_owned()],
            records,
        },
    }
}

/// A build that holds `poll`, `local`, `send`, the shared function, the dependency's generic as
/// the dependency and as the build's own crate instantiate it, and `drop` with the shape hash 98.
fn build(named: &Named) -> Build {
    let own = format!("Cs{}_{}{}", named.own, named.krate.len(), named.krate);
    let records = vec![
        record(named.poll(), 10, 0),
        record(named.local(), 11, 0),
        record(named.send(), 12, 0),
        record(SHARED.to_owned(), 20, 0),
        record(copied(DEPENDENCY), 21, 0),
        record(copied(&own), 21, 0),
        record(named.other("drop"), 98, 0),
    ];
    Build {
        programs: vec![named.krate.to_owned()],
        places: Places::new(&program(named, records).profile),
    }
}

/// A carrying that left the unit or the instantiating crate as recorded would name no local and no
/// generic function of a build, one that took a function by its name alone would carry `drop`
/// under another shape, one that carried to each build in turn would count the shared function
/// twice, and one that tried every instantiating crate for a name the build holds as recorded
/// would give the dependency's own instance's counts to the build's instance too. `only` stands in
/// no build and `cold` has no count, so neither is written.
#[test]
fn two_recordings_give_one_profile_under_each_build_s_names_with_the_counts_added() {
    let programs = [
        program(
            &ONE,
            vec![
                polled(&ONE, 5, 3),
                record(ONE.local(), 11, 3),
                record(ONE.send(), 12, 2),
                record(SHARED.to_owned(), 20, 10),
                record(copied(DEPENDENCY), 21, 4),
                record(ONE.other("only"), 13, 9),
                Record {
                    counters: vec![0, 0],
                    ..record(ONE.other("cold"), 14, 0)
                },
            ],
        ),
        program(
            &TWO,
            vec![
                polled(&TWO, 1, 4),
                record(TWO.local(), 11, 4),
                record(TWO.send(), 12, 6),
                record(TWO.other("drop"), 99, 7),
            ],
        ),
    ];
    let builds = [build(&OWNER), build(&MEASURE)];
    let (profile, given) = carried(&programs, &builds).unwrap();
    let mut expected = vec![
        record(SHARED.to_owned(), 20, 10),
        record(copied(DEPENDENCY), 21, 4),
    ];
    for named in [&OWNER, &MEASURE] {
        expected.push(Record {
            counters: vec![6, 2],
            ..polled(named, 0, 7)
        });
        expected.push(Record {
            counters: vec![7, 2],
            ..record(named.local(), 11, 0)
        });
        expected.push(Record {
            counters: vec![8, 2],
            ..record(named.send(), 12, 0)
        });
    }
    expected.sort_by(|left, right| left.name.cmp(&right.name));
    assert_eq!(profile.header, [":ir"]);
    assert_eq!(profile.records, expected);
    for (given, named) in given.iter().zip([&OWNER, &MEASURE]) {
        let read: Vec<_> = given
            .iter()
            .map(|carried| {
                (
                    carried.program.as_str(),
                    carried.from.as_str(),
                    carried.functions,
                    carried.left,
                    carried.instances.as_slice(),
                )
            })
            .collect();
        let own = |from: &Named| {
            let end =
                |named: &Named| format!("Cs{}_{}{}", named.own, named.krate.len(), named.krate);
            vec![(end(from), end(named))]
        };
        assert_eq!(
            read,
            [
                ("one", "CsAAAAAAAAAAA_8kestrike", 5, 1, own(&ONE).as_slice()),
                ("two", "CsBBBBBBBBBBB_8kestrike", 3, 1, own(&TWO).as_slice()),
            ]
        );
    }
}

/// A rename to a hash of another length would move every later part of the name, and the parts
/// that point back by position would point at other bytes.
#[test]
fn a_crate_hash_of_another_length_is_refused_by_name() {
    let short = Named {
        kernel: "CCCCCCCCCC",
        ..ONE
    };
    let programs = [program(&short, vec![record(short.poll(), 10, 5)])];
    let refused = carried(&programs, &[build(&OWNER)]).map(drop);
    assert_eq!(
        refused,
        Err(
            "the crate hash CsCCCCCCCCCC_8kestrike of one and the crate hash \
             CsPPPPPPPPPPP_8kestrike of owner differ in length, and a name's later parts point \
             back by position"
                .to_owned()
        )
    );
}

#[test]
fn a_recording_off_its_form_is_refused() {
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let program = |source: &str, more: &str| {
        format!(
            "{{\"program\": \"p\", \"command\": \"c\", \"source\": \"{source}\", {more}\"host\": \
             \"h\", \"drive\": \"d\", \"phases\": [{{\"phase\": \"fill\", \"seconds\": 60}}], \
             \"profiles\": [\"a.profraw\"]}}"
        )
    };
    let whole = |commit: &str, programs: &str| {
        format!("{{\"commit\": \"{commit}\", \"programs\": [{programs}]}}")
    };
    let (read, programs) = recording(&whole(commit, &program("repository", ""))).unwrap();
    assert_eq!(read, commit);
    assert_eq!(programs[0].1, [PathBuf::from("a.profraw")]);
    assert!(programs[0].0.get("profiles").is_none());
    assert!(recording(&whole(commit, &program("outside", "\"ground\": \"g\", "))).is_ok());
    for refused in [
        whole(&commit[1..], &program("repository", "")),
        whole(commit, ""),
        whole(commit, &program("outside", "")),
        whole(commit, &program("repository", "\"ground\": \"g\", ")),
        whole(commit, &program("elsewhere", "")),
        whole(commit, &program("repository", "").replace("60", "-1")),
        whole(
            commit,
            &program("repository", "").replace("[\"a.profraw\"]", "[]"),
        ),
        whole(commit, &program("repository", "").replace("\"h\"", "\"\"")),
        format!("{{\"commit\": \"{commit}\", \"commit\": \"{commit}\", \"programs\": []}}"),
    ] {
        assert!(recording(&refused).is_err(), "{refused}");
    }
}

/// The kernel crate's build script reads the compiler from the record's one line
/// `"compiler": "VALUE",`, so a record written on one line, or with the compiler as its last
/// member, would end every guided build at the guard.
#[test]
fn the_record_holds_the_compiler_on_a_line_of_its_own_and_what_each_program_gave_each_build() {
    let mut one = program(&ONE, vec![record_of_poll(), record_of_only()]);
    one.stated
        .insert("program", Value::String(Text::from("one")));
    let programs = [one];
    let builds = [build(&OWNER)];
    let (_, given) = carried(&programs, &builds).unwrap();
    let compiler = "rustc 1.99.0 (b940084d7 2026-09-28)";
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let written = records::record("d1", compiler, commit, &programs, &builds, &given).unwrap();
    let lines: Vec<&str> = written.lines().collect();
    assert_eq!(
        lines[..5],
        [
            "{",
            "  \"sha256\": \"d1\",",
            "  \"compiler\": \"rustc 1.99.0 (b940084d7 2026-09-28)\",",
            "  \"commit\": \"0123456789abcdef0123456789abcdef01234567\",",
            "  \"programs\": [",
        ]
    );
    assert!(written.ends_with("}\n"));
    let read = json::parse_unique(&written).unwrap();
    let expected = json::parse_unique(
        "{\"sha256\": \"d1\", \"compiler\": \"rustc 1.99.0 (b940084d7 2026-09-28)\", \"commit\": \
         \"0123456789abcdef0123456789abcdef01234567\", \"programs\": [{\"program\": \"one\"}], \
         \"builds\": [{\"programs\": [\"owner\"], \"crate\": \"CsPPPPPPPPPPP_8kestrike\", \"carried\": \
         [{\"program\": \"one\", \"crate\": \"CsAAAAAAAAAAA_8kestrike\", \"functions\": 1, \"left\": 1, \
         \"instances\": []}]}]}",
    )
    .unwrap();
    assert_eq!(read, expected);
}

fn record_of_poll() -> Record {
    record(ONE.poll(), 10, 5)
}

fn record_of_only() -> Record {
    record(ONE.other("only"), 13, 9)
}

//! The "The measurement road" table in `docs/agents/tools.md` defines the neighbors each
//! `measure-` tool must name in its usage text, and the guide's subsection "A first line without
//! a device" gives five commands whose words the tools must take and whose lines it names.

use std::fs;
use std::process::{Command, Output};
use std::time::Duration;

use super::{BINARY, package, read, scratch};

const SECTION: &str = "## The measurement road\n";
const POINTER: &str = "docs/agents/tools.md, section The measurement road.";
const FIRST: &str = "### A first line without a device\n";
const LAUNCHED: &str = "bash scripts/tool.sh ";
const BUILT: &str = "target/release/kestrike-tools \"$PWD\" ";
const BUILD: &str = "cargo build --locked --release -p kestrike-tools";
const WITH: &str = "\"debug_assertions\":true}";
const WITHOUT: &str = "\"debug_assertions\":false}";
const REHEARSED: &str = "prints no line from such a file: it exits 0 with an empty standard output \
                         and one note, which names the debug assertions";
const PRINTED: &str = "prints two `MEASURE` lines on standard output, of `hit-latency-p50` and of \
                       `fill-throughput`, and among its notes on standard error one for each of \
                       the kind's five other rows";
const MEMBERS: &str = "\"members\": {\"stand_in\": 1, \"no_install\": 1}}";

fn road() -> Vec<String> {
    let guide = read(&package().join("../../docs/agents/tools.md"));
    let guide = String::from_utf8(guide).expect("the guide is UTF-8");
    let (_, behind) = guide
        .split_once(SECTION)
        .expect("the guide holds the section");
    let section = behind.split("\n## ").next().unwrap_or_default();
    let rows = section.lines().filter(|line| {
        line.starts_with("| ") && !line.starts_with("| Step") && !line.starts_with("| ---")
    });
    rows.map(|row| {
        let tool = row.split('|').nth(2).expect("a row names its tool");
        tool.trim().trim_matches('`').to_owned()
    })
    .collect()
}

fn started(tool: &str, args: &[&str]) -> Output {
    let mut command = Command::new(BINARY);
    command.arg(package().join("../..")).arg(tool).args(args);
    crate::restart::bounded(command, Duration::from_secs(120))
}

#[test]
fn each_measure_tool_of_the_launcher_stands_once_on_the_road_and_names_its_neighbours() {
    let road = road();
    let listed: Vec<&str> = kestrike_tools::tools::NAMES
        .iter()
        .copied()
        .filter(|name| name.starts_with("measure-"))
        .collect();
    assert!(listed.len() >= 9, "{listed:?}");
    for name in &listed {
        let rows = road.iter().filter(|tool| tool == name).count();
        assert_eq!(rows, 1, "{name}: {road:?}");
    }
    let others = road.iter().filter(|tool| !listed.contains(&tool.as_str()));
    assert_eq!(others.collect::<Vec<_>>(), ["kestrike-measure"]);
    for (at, tool) in road.iter().enumerate() {
        if !listed.contains(&tool.as_str()) {
            continue;
        }
        let before = at.checked_sub(1).map(|before| &road[before]);
        let place = match (before, road.get(at + 1)) {
            (None, Some(next)) => format!("first, ahead of {next}"),
            (Some(before), Some(next)) => format!("behind {before} and ahead of {next}"),
            (Some(before), None) => format!("last, behind {before}"),
            (None, None) => panic!("the road holds one tool"),
        };
        let sentence = format!("n the measurement road this tool stands {place}: {POINTER}");
        let args: &[&str] = match tool.as_str() {
            "measure-tape" | "measure-judge" | "measure-raw" => &["--help"],
            _ => &[],
        };
        let run = started(tool, args);
        let text = String::from_utf8_lossy(&[run.stdout, run.stderr].concat()).into_owned();
        let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(flat.matches(&sentence).count(), 1, "{tool}: {flat}");
    }
}

/// The commands of the `sh` block of the guide's subsection [`FIRST`], one a line, and the
/// subsection's text with each run of white space as one space.
fn first_line() -> (Vec<String>, String) {
    let guide = read(&package().join("../../docs/agents/tools.md"));
    let guide = String::from_utf8(guide).expect("the guide is UTF-8");
    let (_, behind) = guide
        .split_once(FIRST)
        .expect("the guide holds the subsection");
    let section = behind.split("\n## ").next().unwrap_or_default();
    let (_, block) = section
        .split_once("```sh\n")
        .expect("the subsection holds a block of commands");
    let (block, _) = block.split_once("```").expect("the block ends");
    let flat = section.split_whitespace().collect::<Vec<_>>().join(" ");
    (block.lines().map(str::to_owned).collect(), flat)
}

/// The guide's subsection "A first line without a device" gives five commands and says what the
/// last one prints. The case runs the four that start a tool, word for word as the block holds
/// them, in the checkout's top level, with this build of the tools in the launcher's place and
/// in the release build's and with the block's three placeholders as paths of a scratch
/// directory. The third command is held to its text, the build of this package.
///
/// The samples file of a dry run states whether its build has debug assertions, and the guide
/// says what `measure-pair lines` prints from each file: no line and one note that names the
/// debug assertions, or the lines of `hit-latency-p50` and of `fill-throughput` with a note for
/// each of the kind's five other rows. Where this build has debug assertions the case reads the
/// first outcome from the file as the dry run wrote it, and then states the header's member as
/// a build without them does; it reads the second outcome from the file whose header states
/// none.
///
/// The case rejects a block with a word that a tool refuses or a workload file that `plan`
/// does not take, a `measure-pair` that prints a line from the file of a build with debug
/// assertions, and a fixture or a row's rule under which the last command prints other lines
/// than the two the guide names.
#[test]
fn the_guide_s_first_line_without_a_device_prints_what_the_guide_says() {
    let (block, text) = first_line();
    let [tape, plan, build, dry, lines] = block.as_slice() else {
        panic!("the block holds five commands: {block:?}");
    };
    assert_eq!(build, BUILD);
    let scratch = scratch();
    let top = package().join("../..");
    let run = |line: &str, prefix: &str| {
        let words = line
            .strip_prefix(prefix)
            .unwrap_or_else(|| panic!("{line}: the command opens otherwise than {prefix}"));
        let words = words.split(" > ").next().unwrap_or_default();
        let mut command = Command::new(BINARY);
        command.arg(&top).current_dir(&top);
        for word in words.split(' ') {
            match word {
                "TAPE" | "PLAN" | "SAMPLES" => command.arg(scratch.0.join(word)),
                word => command.arg(word),
            };
        }
        let output = crate::restart::bounded(command, Duration::from_secs(120));
        let text = |bytes: Vec<u8>| String::from_utf8(bytes).expect("the stream is UTF-8");
        let (out, err) = (text(output.stdout), text(output.stderr));
        assert_eq!(output.status.code(), Some(0), "{line}: {err}");
        (out, err)
    };
    for line in [tape, plan] {
        let (out, _) = run(line, LAUNCHED);
        let (_, name) = line.rsplit_once(" > ").expect("the command names its file");
        fs::write(scratch.0.join(name), out).expect("the file is written");
    }
    let (digest, _) = run(dry, BUILT);
    assert!(digest.starts_with("samples_sha256 "), "{digest}");
    assert_eq!(digest.matches('\n').count(), 1, "{digest}");

    let samples = scratch.0.join("SAMPLES");
    let written = fs::read_to_string(&samples).expect("the samples file reads");
    let header = written.lines().next().expect("a header");
    if header.ends_with(WITH) {
        let (out, err) = run(lines, LAUNCHED);
        assert_eq!(out, "", "a build with debug assertions gives no line");
        assert_eq!(err.lines().count(), 1, "{err}");
        assert!(err.contains("debug assertions"), "{err}");
        assert!(text.contains(REHEARSED), "{text}");
        fs::write(&samples, written.replacen(WITH, WITHOUT, 1)).expect("the file is written");
    } else {
        assert!(header.ends_with(WITHOUT), "{header}");
    }
    let (out, err) = run(lines, LAUNCHED);
    let targets: Vec<&str> = out
        .lines()
        .map(|line| {
            assert!(line.ends_with(MEMBERS), "{line}");
            let named = line.strip_prefix("MEASURE {\"target\": \"io2-served.");
            let named = named.unwrap_or_else(|| panic!("{line}: no line of the kind"));
            named.split('"').next().unwrap_or_default()
        })
        .collect();
    assert_eq!(targets, ["hit-latency-p50", "fill-throughput"], "{out}");
    let others = [
        "hit-latency-p90",
        "hit-latency-p99",
        "hit-latency-large-p99",
        "fill-latency-p99",
        "hit-throughput",
    ];
    for row in others {
        let note = format!("measure-pair: {row}: ");
        let notes = err.lines().filter(|line| line.starts_with(&note)).count();
        assert_eq!(notes, 1, "{row}: {err}");
    }
    assert!(text.contains(PRINTED), "{text}");
}

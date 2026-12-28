//! The "The measurement road" table in `docs/agents/tools.md` defines the neighbors each
//! `measure-` tool must name in its usage text.

use std::process::{Command, Output};
use std::time::Duration;

use super::{BINARY, package, read};

const SECTION: &str = "## The measurement road\n";
const POINTER: &str = "docs/agents/tools.md, section The measurement road.";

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

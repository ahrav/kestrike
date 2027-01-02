//! Runs the guide's capture in Bash with a stand-in as the only executable on PATH. Real jq wraps each reply.

use std::fs;
use std::path::Path;
use std::process::Command;

use super::{Scratch, item, scratch_root, tool, vectors::record};

const AWS: &str = r#"#!/bin/bash
set -euo pipefail
[[ $1 == dynamodb && $2 == execute-statement ]]; shift 2
[[ $AWS_IGNORE_CONFIGURED_ENDPOINT_URLS == true && $AWS_PAGER == '' ]]
profile= region= consistent= paginate= statement= cursor= output=
while (($#)); do
  case $1 in
    --profile) profile=$2; shift 2;;
    --region) region=$2; shift 2;;
    --consistent-read) consistent=yes; shift;;
    --no-paginate) paginate=no; shift;;
    --statement) statement=$2; shift 2;;
    --cli-input-json) cursor=$2; shift 2;;
    --output) output=$2; shift 2;;
    *) exit 90;;
  esac
done
[[ $profile == reader && $region == us-east-1 && $statement == 'SELECT * FROM "zone-table"' ]]
[[ $consistent == yes && $paginate == no && $output == json ]]
page=$("$JQ" -er 'if .=={} then "first" elif .=={NextToken:"a b\t[\"c\"]\n"} then "middle" elif .=={NextToken:"two"} then "last" else error("unexpected cursor") end' <<< "$cursor")
prior=$(<calls); echo "$page" >> calls
[[ $prior != *"$page"* ]] || exit 91
/bin/cat "$page"
if [[ $MODE == failed && $page == middle ]]; then exit 17; fi
"#;

fn capture_command() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let guide = fs::read_to_string(root.join("../../docs/agents/tools.md")).unwrap();
    let section = guide.split_once("\n## The tool shard-reaches\n").unwrap().1;
    let script = section
        .split_once("```bash\n")
        .unwrap()
        .1
        .split_once("\n```")
        .unwrap()
        .0;
    let script = script
        .replace("'<region>'", "'us-east-1'")
        .replace("'<table>'", "'zone-table'")
        .replace("'<store-read-profile>'", "'reader'");
    format!("jq() {{ \"$JQ\" \"$@\"; }}\n{script}")
}

#[test]
fn the_guides_capture_follows_service_tokens_and_leaves_failed_runs_unfinished() {
    let jq = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join("jq"))
        .find(|path| path.is_file())
        .expect("the capture case needs jq on PATH")
        .canonicalize()
        .unwrap();
    let command = capture_command();
    let token = r#""a b\t[\"c\"]\n""#;
    for (mode, middle) in [
        ("whole", r#"{"Items":[],"NextToken":"two"}"#.to_owned()),
        ("repeat", format!(r#"{{"Items":[],"NextToken":{token}}}"#)),
        ("missing-items", r#"{"NextToken":"two"}"#.to_owned()),
        ("failed", r#"{"Items":[]}"#.to_owned()),
        (
            "last-key",
            r#"{"Items":[],"LastEvaluatedKey":{"pk":{"S":"x"}}}"#.to_owned(),
        ),
    ] {
        let scratch = Scratch::within(scratch_root(), "shard-reaches-collect");
        let d = &scratch.0;
        crate::stand_in::executable(&d.join("aws"), AWS);
        fs::write(d.join("calls"), "").unwrap();
        fs::write(d.join("first"), format!(r#"{{"Items":[{{"pk":{{"S":"volume#a"}},"val":{{"B":"eA=="}},"ver":{{"N":"9007199254740993"}}}}],"NextToken":{token}}}"#)).unwrap();
        fs::write(d.join("middle"), middle).unwrap();
        let row = item("shard#7", &record(2, 0));
        fs::write(d.join("last"), format!(r#"{{"Items":[{row}]}}"#)).unwrap();
        let captured = Command::new("/bin/bash")
            .args(["-c", &command])
            .env_clear()
            .env("PATH", d)
            .env("JQ", &jq)
            .env("HOME", d)
            .env("MODE", mode)
            .current_dir(d)
            .output()
            .unwrap();
        assert_eq!(
            captured.status.success(),
            mode == "whole",
            "{mode}: {}",
            String::from_utf8_lossy(&captured.stderr)
        );
        let calls = fs::read_to_string(d.join("calls")).unwrap();
        assert_eq!(
            calls,
            if mode == "whole" {
                "first\nmiddle\nlast\n"
            } else {
                "first\nmiddle\n"
            },
            "{mode}"
        );
        let path = d.join("shard-reaches.jsonl");
        let read = tool(&path).output().unwrap();
        if mode == "whole" {
            assert_eq!(read.status.code(), Some(0));
            let kept = fs::read_to_string(path).unwrap();
            for bytes in [
                row.as_str(),
                r#""val":{"B":"eA=="}"#,
                r#""ver":{"N":"9007199254740993"}"#,
                r#""count":0"#,
                token,
            ] {
                assert!(kept.contains(bytes), "{kept}");
            }
            assert!(
                String::from_utf8(read.stdout)
                    .unwrap()
                    .contains("key=shard#7 shard=7 format=2 reach=shared source=by the format")
            );
        } else {
            assert_eq!(read.status.code(), Some(5), "{mode}");
            assert!(
                String::from_utf8(read.stderr)
                    .unwrap()
                    .contains("page chain")
            );
        }
    }
}

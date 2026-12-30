#![cfg(target_os = "linux")]

use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

const BINARY: &str = env!("CARGO_BIN_EXE_kestrike-tools");
const PATH: &str = "/work/target/release/kestrike-measure";

fn record() -> String {
    format!(
        "{{\"reason\":\"compiler-artifact\",\"package_id\":\"path+file:///work/crates/kestrike#0.1.0\",\
         \"target\":{{\"kind\":[\"bin\"],\"crate_types\":[\"bin\"],\"name\":\"kestrike-measure\",\
         \"src_path\":\"/work/s.rs\"}},\"executable\":\"{PATH}\",\"fresh\":false}}\n"
    )
}

fn ran(args: &[&str], input: &str) -> (Option<i32>, String, String) {
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut child = Command::new("timeout")
        .args(["-k", "5", "300", BINARY])
        .arg(top)
        .arg("bin-executable")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the tools binary starts");
    let mut stdin = child.stdin.take().expect("the child's standard input");
    stdin
        .write_all(input.as_bytes())
        .expect("the input is written");
    drop(stdin);
    let output = child.wait_with_output().expect("the tools binary ends");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn one_record_on_standard_input_exits_0_with_the_path_on_standard_output_alone() {
    assert_eq!(
        ran(&["kestrike-measure"], &record()),
        (Some(0), format!("{PATH}\n"), String::new())
    );
}

#[test]
fn two_records_exit_1_with_the_count_on_standard_error_alone() {
    let line = "bin-executable: read 2 absolute paths of the bin target 'kestrike-measure' \
                with no escape, not one\n";
    assert_eq!(
        ran(&["kestrike-measure"], &[record(), record()].concat()),
        (Some(1), String::new(), line.to_owned())
    );
}

#[test]
fn no_operand_exits_2_with_the_usage_on_standard_error_alone() {
    let usage = "bin-executable: usage: bin-executable NAME\n".to_owned();
    assert_eq!(ran(&[], ""), (Some(2), String::new(), usage));
}

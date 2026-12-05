use std::path::Path;

use super::{Carried, Said, Short, finished, made, relative};
use crate::args::Parsed;
use crate::environ::Environ;
use crate::hardware_host::Observer;
use crate::hardware_run::options::parsed;
use crate::json::{Object, Value};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::test_run::{Request, Run, Stop};
use crate::text::Text;

#[test]
fn a_path_is_written_relative_to_the_working_directory_as_relpath_writes_it() {
    for (path, start, wanted) in [
        ("/a/b/artifacts", "/a/b", "artifacts"),
        ("/a/b/target/hardware", "/a/b", "target/hardware"),
        ("/a/artifacts", "/a/b/tree", "../../artifacts"),
        ("/a/b", "/a/b", "."),
        ("/", "/a", ".."),
        ("/a/bc", "/a/b", "../bc"),
    ] {
        assert_eq!(
            relative(Path::new(path), Path::new(start)).to_string(),
            wanted,
            "{path} from {start}"
        );
    }
}

#[test]
fn the_made_role_holds_the_process_s_environment_with_the_file_s_pairs_over_it() {
    let os = |text: &str| std::ffi::OsString::from(text);
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = Scratch::new("hardware-run-made");
    let file = scratch.0.join("owner.env");
    std::fs::write(&file, "KESTRIKE_MAPPINGS=/file\nKESTRIKE_NEW=1\n")
        .expect("the file is written");
    let environ = vec![
        (os("KESTRIKE_MAPPINGS"), os("/process")),
        (os("KESTRIKE_KEPT"), os("process")),
    ];
    let options = |environment: Option<&Path>| {
        let mut arguments: Vec<std::ffi::OsString> = [
            "--platform",
            "aarch64-r8gb-8xlarge-ebs",
            "--profile",
            "spdk-volume",
            "--role",
            "owner",
            "--artifacts",
        ]
        .into_iter()
        .map(os)
        .collect();
        arguments.push(scratch.0.clone().into_os_string());
        if let Some(path) = environment {
            arguments.push(os("--environment"));
            arguments.push(path.as_os_str().to_os_string());
        }
        match parsed(&top, &arguments) {
            Parsed::Run(options) => options,
            _ => panic!("the arguments parse"),
        }
    };
    let held = |environment: Option<&Path>| match made(&options(environment), &environ) {
        Ok(made) => made.environment().clone(),
        Err(short) => panic!("the role is made, not {short:?}"),
    };
    assert_eq!(
        held(Some(&file)),
        vec![
            (os("KESTRIKE_MAPPINGS"), os("/file")),
            (os("KESTRIKE_KEPT"), os("process")),
            (os("KESTRIKE_NEW"), os("1")),
        ]
    );
    assert_eq!(held(None), environ);
}

fn carried<'r>(
    interrupt: &'r Interrupt,
    environ: &'r Environ,
    failure: Option<&str>,
) -> Carried<'r> {
    let request = Request {
        test: Text::from("owner"),
        package: Text::from("kestrike"),
        cargo: std::ffi::OsString::from("cargo"),
        artifacts: std::path::PathBuf::from("/nonexistent"),
        run_id: None,
        lane: "hardware-spdk-volume-owner".to_owned(),
    };
    let mut section = Object::new();
    section.insert(
        "first_failure",
        failure.map_or(Value::Null, |failure| Value::String(Text::from(failure))),
    );
    section.insert("credited", Value::Bool(false));
    let mut receipt = Object::new();
    receipt.insert("hardware", Value::Object(section));
    Carried {
        run: Run::new(request, interrupt, environ),
        receipt,
    }
}

fn observer(directory: &Path) -> Observer {
    Observer::new(
        directory.as_os_str(),
        std::ffi::OsStr::new("ep-1"),
        Text::from("spdk-volume"),
        Text::from("owner"),
        std::time::Duration::from_secs(5),
    )
}

fn ending(carried: &mut Carried<'_>) -> (Value, Value) {
    let section = carried.section();
    (
        section
            .get("first_failure")
            .cloned()
            .expect("a first failure member"),
        section.get("credited").cloned().expect("a credited member"),
    )
}

#[test]
fn the_end_names_a_signal_ahead_of_the_no_case_sentence_and_keeps_an_earlier_failure() {
    let environ = Environ::new();
    let label = Text::from("spdk-volume/owner");
    let silent = observer(Path::new(""));
    let no_case = Value::String(Text::from(
        "no case of spdk-volume/owner ran: this library does not run a role's cases yet",
    ));
    let quiet = Interrupt::new();
    let mut built = carried(&quiet, &environ, None);
    assert_eq!(finished(&mut built, &silent, &quiet, &label, 1), 1);
    assert_eq!(ending(&mut built), (no_case, Value::Bool(false)));
    let signalled = Interrupt::new();
    signalled.record(15);
    let mut built = carried(&signalled, &environ, None);
    assert_eq!(finished(&mut built, &silent, &signalled, &label, 1), 5);
    assert_eq!(
        ending(&mut built),
        (
            Value::String(Text::from("interrupted by signal 15")),
            Value::Bool(false)
        )
    );
    let mut refused = carried(&signalled, &environ, Some("the registry was refused"));
    assert_eq!(finished(&mut refused, &silent, &signalled, &label, 2), 5);
    assert_eq!(
        ending(&mut refused),
        (
            Value::String(Text::from("the registry was refused")),
            Value::Bool(false)
        )
    );
}

#[test]
fn a_code_of_0_is_credited_unless_its_end_cannot_be_appended() {
    let environ = Environ::new();
    let label = Text::from("spdk-volume/owner");
    let quiet = Interrupt::new();
    let mut clean = carried(&quiet, &environ, None);
    assert_eq!(
        finished(&mut clean, &observer(Path::new("")), &quiet, &label, 0),
        0
    );
    assert_eq!(ending(&mut clean), (Value::Null, Value::Bool(true)));
    let scratch = Scratch::new("hardware-run-end");
    std::fs::create_dir(scratch.0.join("ep-1.jsonl")).expect("the log's name is taken");
    let taken = observer(&scratch.0);
    let mut refused = carried(&quiet, &environ, None);
    assert_eq!(finished(&mut refused, &taken, &quiet, &label, 0), 2);
    let (failure, credited) = ending(&mut refused);
    assert!(
        matches!(&failure, Value::String(text) if text.starts_with(&Text::from("the role could not record its end: "))),
        "{failure:?}"
    );
    assert_eq!(credited, Value::Bool(false));
    let mut uncredited = carried(&quiet, &environ, Some("the build exited 101"));
    assert_eq!(finished(&mut uncredited, &taken, &quiet, &label, 1), 1);
    assert_eq!(
        ending(&mut uncredited).0,
        Value::String(Text::from("the build exited 101"))
    );
    static LATE: Interrupt = Interrupt::new();
    let scratch = Scratch::new("hardware-run-late");
    let log = scratch.0.join("ep-1.jsonl");
    std::fs::write(&log, "").expect("the log is made");
    let held = std::fs::File::open(&log).expect("the log opens");
    held.lock().expect("the case takes the log's lock");
    let directory = scratch.0.clone();
    let late = std::thread::spawn(move || {
        let environ: &'static Environ = Box::leak(Box::new(Environ::new()));
        let mut late = carried(&LATE, environ, None);
        let label = Text::from("spdk-volume/owner");
        let code = finished(&mut late, &observer(&directory), &LATE, &label, 0);
        (code, ending(&mut late))
    });
    std::thread::sleep(std::time::Duration::from_secs(1));
    LATE.record(2);
    held.unlock().expect("the case gives the lock back");
    let (code, (failure, credited)) = late.join().expect("the end returns");
    assert_eq!(
        code, 5,
        "a signal recorded during the append interrupts a code of 0"
    );
    assert_eq!(
        failure,
        Value::String(Text::from("interrupted by signal 2"))
    );
    assert_eq!(credited, Value::Bool(false));
    let appended = std::fs::read_to_string(&log).expect("the log reads");
    assert!(
        appended.contains("\"status\": 0,"),
        "the event takes the code of the first read: {appended}"
    );
}

#[test]
fn a_member_the_run_s_record_lacks_is_a_fault_that_names_it() {
    let (environ, interrupt) = (Environ::new(), Interrupt::new());
    let unopened = carried(&interrupt, &environ, None);
    match unopened.recorded("dirty") {
        Err(Stop::Fault(reason)) => {
            assert_eq!(reason, Text::from("the run's record holds no dirty"))
        }
        other => panic!("a fault, not {other:?}"),
    }
    assert_eq!(
        unopened.recorded("test_id").ok(),
        Some(Value::String(Text::from("owner")))
    );
}

#[test]
fn a_name_the_process_holds_and_the_file_lacks_is_refused() {
    let os = |text: &str| std::ffi::OsString::from(text);
    let top = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = Scratch::new("hardware-run-lacks");
    let file = scratch.0.join("owner.env");
    std::fs::write(&file, "KESTRIKE_OTHER=1\n").expect("the file is written");
    let mut arguments: Vec<std::ffi::OsString> = [
        "--platform",
        "aarch64-r8gb-8xlarge-ebs",
        "--profile",
        "spdk-volume",
        "--role",
        "owner",
        "--environment",
    ]
    .into_iter()
    .map(os)
    .collect();
    arguments.push(file.clone().into_os_string());
    let Parsed::Run(options) = parsed(&top, &arguments) else {
        panic!("the arguments parse");
    };
    let environ = vec![(os("KESTRIKE_MAPPINGS"), os("/process"))];
    match made(&options, &environ) {
        Err(Short::Rejected(sentence)) => assert_eq!(
            sentence,
            Text::from(format!(
                "role environment {} lacks ['KESTRIKE_MAPPINGS'] for spdk-volume/owner",
                file.display()
            ))
        ),
        Err(short) => panic!("a rejection, not {short:?}"),
        Ok(_) => panic!("the role is refused"),
    }
}

#[derive(Default)]
struct Recording {
    said: Vec<String>,
}

impl std::io::Write for Recording {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.said.push(format!(
            "write {}",
            String::from_utf8_lossy(bytes).escape_debug()
        ));
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.said.push("flush".to_owned());
        Ok(())
    }
}

#[test]
fn each_line_reaches_a_terminal_with_its_flush_and_another_stream_at_the_end_in_one_write() {
    let mut terminal = Recording::default();
    let mut said = Said::new(&mut terminal, true);
    said.line(&Text::from("one")).expect("the line is written");
    assert_eq!(said.out.said, ["write one\\n", "flush"]);
    said.line(&Text::from("two")).expect("the line is written");
    assert_eq!(
        said.out.said,
        ["write one\\n", "flush", "write two\\n", "flush"]
    );
    said.finish().expect("the stream is flushed");
    assert_eq!(
        terminal.said,
        ["write one\\n", "flush", "write two\\n", "flush", "flush"]
    );
    let mut pipe = Recording::default();
    let mut said = Said::new(&mut pipe, false);
    said.line(&Text::from("one")).expect("the line is kept");
    said.line(&Text::from("two")).expect("the line is kept");
    assert!(
        said.out.said.is_empty(),
        "nothing is written ahead of the end"
    );
    said.finish().expect("the lines are written");
    assert_eq!(pipe.said, ["write one\\ntwo\\n", "flush"]);
}

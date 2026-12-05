use std::ffi::OsString;
use std::fs;

use super::{Request, Run};
use crate::environ::Environ;
use crate::heap::limited;
use crate::json::{self, Value};
use crate::paths::tests::Scratch;
use crate::process::Interrupt;
use crate::test_run::Stop;
use crate::text::{Text, text};

/// The writer writes each `é` as a six-byte escape, so the 400,000 escapes occupy 2,400,000 bytes,
/// above the limit of 2 MiB, where the member itself occupies 800,000 bytes. The member of
/// 800,000 bytes in ASCII fits because each `e` occupies one byte of the text.
#[test]
fn a_record_whose_text_finds_no_room_is_a_fault_and_the_saved_record_stays() {
    let scratch = Scratch::new("test-run-save-unfit");
    let (interrupt, environ) = (Interrupt::new(), Environ::new());
    let request = Request {
        test: Text::from("a::b"),
        package: Text::from("p"),
        cargo: OsString::from("cargo"),
        artifacts: scratch.0.clone(),
        run_id: None,
        lane: "lane".to_owned(),
    };
    let mut run = Run::new(request, &interrupt, &environ);
    run.dir = Some(scratch.0.clone());
    let path = scratch.0.join("artifact.json");
    let limit = 2 << 20;
    let (plain, wide) = ("e".repeat(800_000), "\u{e9}".repeat(400_000));
    let member = |text: &str| Value::String(Text::from(text));
    let read = || fs::read(&path).expect("the record reads");
    let first = limited(limit, || run.save());
    let small = read();
    run.record_mut().insert("revision", member(&plain));
    let narrow = limited(limit, || run.save());
    let saved = read();
    run.record_mut().insert("revision", member(&wide));
    let refused = limited(limit, || run.save());
    let kept = read();
    let whole = run.save();
    let written = read();
    assert_eq!(first, Ok(()));
    let unopened = Run::new(run.request.clone(), &interrupt, &environ);
    let mut text = json::indented_by_nonfinite(&Value::Object(unopened.record), 2);
    text.push('\n');
    assert_eq!(small, text.into_bytes());
    assert_eq!(narrow, Ok(()));
    assert!(
        saved.len() > plain.len() && saved.len() < limit,
        "{} bytes",
        saved.len()
    );
    assert_eq!(
        refused,
        Err(Stop::Fault(text!(
            "save: ",
            &path,
            ": the record does not fit in memory"
        )))
    );
    assert_eq!(kept, saved, "the earlier save's bytes stand");
    assert_eq!(whole, Ok(()));
    assert!(written.len() > limit, "{} bytes", written.len());
    let mut text = json::indented_by_nonfinite(&Value::Object(run.record().clone()), 2);
    text.push('\n');
    assert_eq!(written, text.into_bytes());
}

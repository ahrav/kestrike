use super::compiled_executables;

/// One artifact message of the bin target `name` with `rest` as its further members.
fn message(kind: &str, name: &str, rest: &str) -> String {
    format!(
        "{{\"reason\":\"compiler-artifact\",\"target\":{{\"kind\":[\"{kind}\"],\"name\":\"{name}\"}},{rest}}}\n"
    )
}

/// The executables of a bin target that a build compiled are those of its artifact messages that
/// are no test's and read `fresh` false, in the messages' order. Among eight messages that name
/// the target `kestrike-bind`, two count. The others give none: one of a test profile, one that
/// reads `fresh` true, one with no `fresh`, one of the kind `lib`, one whose executable is null
/// and one of another reason. A message of the target `kestrike-client` counts for that name
/// alone, and a line that is no JSON and a line of the build's own output are passed over. A
/// reader that took every executable a message names for the target, whatever its reason, its
/// profile, its kind and its `fresh`, would give seven.
#[test]
fn the_compiled_executables_of_a_bin_target_are_those_of_its_fresh_false_messages_that_are_no_test_s()
 {
    let built = "\"profile\":{\"test\":false},\"fresh\":false";
    let text = [
        message("bin", "kestrike-bind", &format!("{built},\"executable\":\"/d/release/first\"")),
        message(
            "bin",
            "kestrike-bind",
            "\"profile\":{\"test\":true},\"fresh\":false,\"executable\":\"/d/release/deps/tested\"",
        ),
        message(
            "bin",
            "kestrike-bind",
            "\"profile\":{\"test\":false},\"fresh\":true,\"executable\":\"/d/release/kept\"",
        ),
        message(
            "bin",
            "kestrike-bind",
            "\"profile\":{\"test\":false},\"executable\":\"/d/release/unsaid\"",
        ),
        message("lib", "kestrike-bind", &format!("{built},\"executable\":\"/d/release/library\"")),
        message("bin", "kestrike-bind", &format!("{built},\"executable\":null")),
        "{\"reason\":\"compiler-message\",\"target\":{\"kind\":[\"bin\"],\"name\":\"kestrike-bind\"},\
         \"profile\":{\"test\":false},\"fresh\":false,\"executable\":\"/d/release/said\"}\n"
            .to_owned(),
        message("bin", "kestrike-client", &format!("{built},\"executable\":\"/d/release/client\"")),
        "{ no message\n".to_owned(),
        "   Compiling kestrike v0.1.0\n".to_owned(),
        message("bin", "kestrike-bind", &format!("{built},\"executable\":\"/d/release/second\"")),
    ]
    .concat();
    assert_eq!(
        compiled_executables(text.clone(), "kestrike-bind"),
        Ok(vec![
            "/d/release/first".to_owned(),
            "/d/release/second".to_owned()
        ])
    );
    assert_eq!(
        compiled_executables(text.clone(), "kestrike-client"),
        Ok(vec!["/d/release/client".to_owned()])
    );
    assert_eq!(compiled_executables(text, "kestrike-soak"), Ok(Vec::new()));
}

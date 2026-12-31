use super::BuiltHere;

/// A lab build opens a device on the host that its build named and on no other: another instance, a binary with no
/// name and a host whose instance cannot be read are each refused with both names and the act. An empty name, as
/// an unset shell variable leaves it, is none, so two empty names are no match.
#[test]
fn a_lab_build_is_held_to_the_instance_that_its_build_named() {
    let (here, there) = ("i-0123456789abcdef0", "i-0fedcba9876543210");
    assert!(BuiltHere::judged(Some(here), Some(here)).is_ok());
    let told = |built: &str, runs: &str| {
        format!(
            "this lab build names {built} as the host that built it, and the running host shows {runs}: build it \
             on the host that runs it"
        )
    };
    for (built, runs, line) in [
        (Some(there), Some(here), told(there, here)),
        (None, Some(here), told("no instance", here)),
        (Some(here), None, told(here, "no instance")),
        (None, None, told("no instance", "no instance")),
        (Some(""), Some(""), told("no instance", "no instance")),
    ] {
        let refused = BuiltHere::judged(built, runs).expect_err(&line);
        assert_eq!(refused.to_string(), line);
    }
}

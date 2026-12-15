use super::{Injection, WITNESS};
use crate::text::Text;

#[test]
fn each_injection_is_named_by_its_name_alone_and_carries_its_label() {
    for (name, injection, label) in [
        (
            "controller-disable",
            Injection::ControllerDisable,
            "controller-reset",
        ),
        ("sigkill", Injection::Sigkill, "process-kill"),
    ] {
        assert_eq!(Injection::named(&Text::from(name)), Some(injection));
        assert_eq!(injection.name(), name);
        assert_eq!(injection.label(), label);
        assert_eq!(Injection::named(&Text::from(label)), None, "{label}");
        let surrogate_after = Text::from_code_points(name.chars().map(u32::from).chain([0xd800]))
            .expect("a surrogate is a code point");
        assert_eq!(Injection::named(&surrogate_after), None, "{name}");
    }
}

#[test]
fn a_text_beside_a_name_names_no_injection() {
    let surrogate = Text::from_code_points([0xd800]).expect("a surrogate is a code point");
    for text in [
        Text::new(),
        Text::from("SIGKILL"),
        Text::from("sigkill "),
        Text::from(" sigkill"),
        Text::from("controller_disable"),
        Text::from("sigterm"),
        surrogate,
    ] {
        assert_eq!(Injection::named(&text), None, "{text:?}");
    }
}

#[test]
fn the_witness_names_stand_in_the_order_a_repeat_is_read() {
    assert_eq!(WITNESS, ["retained", "residual", "persisted"]);
}

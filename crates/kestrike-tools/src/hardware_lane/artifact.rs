//! The stem of the evidence files the hardware lane writes for one case: the case's ID with each `::`
//! replaced by `-`. A Rust test path holds no `-`, so each stem names one case ID.

use crate::text::Text;

/// `artifact_name` replaces each `::` of `case` by `-`, from the left without overlaps, so `a:::b` gives
/// `a-:b`.
pub fn artifact_name(case: &Text) -> Text {
    case.replace(&Text::from("::"), &Text::from("-"))
}

#[cfg(test)]
mod tests {
    use super::artifact_name;
    use crate::text::Text;

    /// Each pair is a case ID and the stem the lane gives it under Python 3.9.25. A run of three colons
    /// leaves its third, and a lone surrogate stands as it is.
    #[test]
    fn each_case_id_gives_the_lanes_stem() {
        let surrogate = |middle: &str| {
            let mut text = Text::from(middle);
            text.push_code_point(0xdc80)
                .expect("a surrogate is a code point");
            text
        };
        let rows = [
            ("a::b::c", "a-b-c"),
            ("a:::b", "a-:b"),
            ("::", "-"),
            ("a::::b", "a--b"),
            ("", ""),
            ("::a::", "-a-"),
            ("/root::x", "/root-x"),
        ];
        for (case, stem) in rows {
            assert_eq!(artifact_name(&Text::from(case)), Text::from(stem), "{case}");
        }
        let mut case = surrogate("a::");
        case.push_str("::b");
        let mut stem = surrogate("a-");
        stem.push_str("-b");
        assert_eq!(artifact_name(&case), stem);
    }
}

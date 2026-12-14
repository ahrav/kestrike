use super::*;

fn line(class: &str, cluster: bool, fails: Option<&str>) -> Line {
    Line {
        class: Text::from(class),
        cluster,
        fails: fails.map(Text::from),
    }
}

#[test]
fn a_listing_gives_each_profile_its_class_its_cluster_mark_and_its_fails_words() {
    let text = "campaign capabilities\n\
                profile: upload class=live seeds=4\n\
                profile: cluster-broad seeds=2 class=live class=other\n\
                profile: k9-control\n\
                cluster: cluster-broad nodes=3\n\
                fails: k9-control violation 7 the rule\n\
                fails: unlisted violation 9\n\
                cluster: unlisted\n\
                profile:\n\
                other: upload\n";
    let listing = parse_listing(&Text::from(text));
    let expected = vec![
        (Text::from("upload"), line("live", false, None)),
        (Text::from("cluster-broad"), line("live", true, None)),
        (
            Text::from("k9-control"),
            line("", false, Some("violation 7 the rule")),
        ),
    ];
    assert_eq!(listing, expected);
    assert_eq!(
        crate::json::text(&listing[2].1.value()),
        r#"{"class":"","cluster":false,"fails":"violation 7 the rule"}"#
    );
    assert_eq!(
        crate::json::text(&listing[0].1.value()),
        r#"{"class":"live","cluster":false,"fails":null}"#
    );
}

#[test]
fn a_later_line_of_a_name_replaces_the_earlier_one_at_the_first_ones_place() {
    let text = "profile: a class=one\nprofile: b\nfails: a first\nprofile: a class=two\nfails: a \
                second words\nfails: b";
    let listing = parse_listing(&Text::from(text));
    let expected = vec![
        (Text::from("a"), line("two", false, Some("second words"))),
        (Text::from("b"), line("", false, Some(""))),
    ];
    assert_eq!(listing, expected);
}

#[test]
fn a_line_is_cut_at_its_first_colon_and_space_and_a_name_at_its_first_space() {
    let text = "profile:upload class=x\nprofile:  spaced\tclass=tab\rfails: spaced\tclass=tab \
                words\nfails:  spaced none\ncluster: spaced\tclass=tab";
    let listing = parse_listing(&Text::from(text));
    let expected = vec![(Text::from("spaced"), line("tab", false, None))];
    assert_eq!(
        listing, expected,
        "a tab ends no name on a fails or cluster line"
    );
    let colons = parse_listing(&Text::from(
        "profile: a: b class=x\nfails: a: b: c\ncluster: a:",
    ));
    let expected = vec![(Text::from("a:"), line("x", true, Some("b: c")))];
    assert_eq!(
        colons, expected,
        "a line is cut at its first colon and space"
    );
    assert_eq!(
        crate::json::text(&colons[0].1.value()),
        r#"{"class":"x","cluster":true,"fails":"b: c"}"#
    );
}

#[test]
fn a_control_adds_its_defect_to_the_swept_profiles_where_the_worker_lists_it() {
    let listing = parse_listing(&Text::from("profile: upload\nprofile: k9-control\n"));
    let profiles = vec!["upload".to_owned(), "upload".to_owned()];
    assert_eq!(swept(&profiles, "", &listing), profiles);
    assert_eq!(swept(&profiles, "another-binary", &listing), profiles);
    assert_eq!(swept(&profiles, "upload", &listing), profiles);
    assert_eq!(
        swept(&profiles, "k9-control", &listing),
        ["upload", "upload", "k9-control"]
    );
}

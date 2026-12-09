use super::*;

#[test]
fn denied_type_probe_stops_the_current_listing_before_the_next_match() {
    let dir = crate::paths::tests::Scratch::new("census-listing");
    let kind = dir.0.metadata().unwrap().file_type();
    let selectors = selectors(&Text::from("leaf*/child")).unwrap();
    for denied in [false, true] {
        let first = if denied {
            Err(io::ErrorKind::PermissionDenied.into())
        } else {
            Ok(Some(kind))
        };
        let mut entries = vec![
            Listed {
                name: "miss".into(),
                kind: Some(first),
            },
            Listed {
                name: "leaf".into(),
                kind: Some(Ok(Some(kind))),
            },
        ]
        .into_iter();
        let found = next_entry(&dir.0, &mut entries, &selectors, 0).unwrap();
        assert_eq!(
            found.map(|(name, _, i)| (name, i)),
            (!denied).then(|| (Text::from("leaf"), 1))
        );
    }
}

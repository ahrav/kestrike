//! The reader of the kernel's IPv6 route counts, `route_census`, held to the text of `rt6_stats`.

use std::io;

use super::route_census;
use crate::bind::fixture::Fixture;

/// `route_census` hands out the seven counts of `rt6_stats` as the file holds them, each in its place. A file of
/// seven distinct counts, none of them zero, reads as those seven numbers in the file's order: the expected
/// array is each field's value worked by hand, as `0b03` is 11 times 256 and 3. A reader that left a count out,
/// handed two out in each other's places or read a field in another base would hand out another array. A field
/// that is no hexadecimal number refuses the file as `InvalidData` in the third place and in the sixth as well,
/// two of the places that the census of a capture's IPv6 program leaves out (`Host::shown_census`): the reader
/// holds every field to its form, whichever of its callers compares the count.
#[test]
fn the_route_census_is_the_file_s_seven_counts_each_in_its_place() {
    let fixture = Fixture::new(512);
    let net = fixture.root.join("proc/thread-self/net");
    let read = |text: &str| {
        fixture.file("proc/thread-self/net/rt6_stats", text);
        route_census(&net).map_err(|error| error.kind())
    };
    assert_eq!(
        read("0011 002a 0b03 00c4 0105 f006 0a17\n"),
        Ok([17, 42, 2819, 196, 261, 61446, 2583])
    );
    for (text, place) in [
        ("0011 002a 0b0g 00c4 0105 f006 0a17\n", "third"),
        ("0011 002a 0b03 00c4 0105 f00g 0a17\n", "sixth"),
    ] {
        assert_eq!(
            read(text),
            Err(io::ErrorKind::InvalidData),
            "a field that is no hexadecimal number in the {place} place"
        );
    }
}

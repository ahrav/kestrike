//! The last line under reasons of every length: what each of its two streams gets.
//!
//! The room of the cases holds 64 bytes. The tag takes 8, the head 12, the act 17 and the line feed 1, so
//! the room leaves the reason 26.

use super::last_line;

const TAG: &str = "custody ";
const HEAD: &str = "owner: run: ";
const ACT: [&str; 2] = ["; ", "end the process"];

/// What the stream without a tag gets for a reason of which `kept` stands in the line.
fn untagged(kept: &str) -> String {
    format!("owner: run: {kept}; end the process\n")
}

/// Makes the line of `reason` in a room of 64 bytes and holds the stream without a tag to the line of
/// `kept`, and the stream with one to the tag and that same line.
#[track_caller]
fn both_streams_get(reason: &[&str], kept: &str) {
    let mut room = [0_u8; 64];
    let (plain, tagged) = last_line(&mut room, TAG, HEAD, reason, &ACT);
    let expected = untagged(kept);
    assert_eq!(
        String::from_utf8_lossy(plain),
        expected,
        "the stream without a tag"
    );
    assert_eq!(
        String::from_utf8_lossy(tagged),
        format!("custody {expected}"),
        "the stream with the tag"
    );
}

/// A reason of the 26 bytes the room leaves is written whole, and the line fills the room to its last
/// byte, on both streams.
#[test]
fn a_reason_that_fits_the_room_exactly_is_written_whole() {
    let reason = "a".repeat(26);
    both_streams_get(&[&reason], &reason);
}

/// A reason one byte longer than the room leaves loses that byte, and the act and the line feed stand
/// whole. The case rejects a line that is written in its order into one room, where the reason's last
/// byte takes the place of the act's.
#[test]
fn a_reason_one_byte_too_long_loses_that_byte_and_the_act_stands() {
    let reason = "a".repeat(27);
    both_streams_get(&[&reason], &"a".repeat(26));
}

/// A reason whose 26th and 27th bytes are one character is cut ahead of that character: the line holds 25
/// bytes of it and no part of a character. The case rejects a cut at the room's byte count alone.
#[test]
fn a_reason_is_cut_at_a_character_s_boundary() {
    let reason = format!("a{}", "é".repeat(40));
    both_streams_get(&[&reason], &format!("a{}", "é".repeat(12)));
}

/// A reason several times the room's length leaves the tag, the head, the act and the line feed whole.
/// The case rejects a line whose reason pushes its act out of the room.
#[test]
fn a_reason_longer_than_the_room_keeps_the_tag_the_act_and_the_line_feed() {
    let reason = "b".repeat(200);
    both_streams_get(&[&reason], &"b".repeat(26));
}

/// A reason in parts is cut in the part that passes the room's end, and no part behind the cut is
/// written: a later, shorter part does not follow a part that was cut. That holds where the cut left room
/// as well: a part of 27 bytes whose last character takes two is cut to 25, and the part of one byte behind
/// it, which the 26th byte of the room would hold, is not written.
///
/// The case rejects a line that goes on with its next part behind a cut, which would join the head of one
/// part to a later one.
#[test]
fn a_reason_in_parts_ends_at_its_cut() {
    let first = "a".repeat(20);
    both_streams_get(&[&first, "; ", "cccccccccc"], &format!("{first}; cccc"));
    let long = "a".repeat(30);
    both_streams_get(&[&long, "; ", "c"], &"a".repeat(26));
    let odd = format!("a{}", "é".repeat(13));
    both_streams_get(&[&odd, "c"], &format!("a{}", "é".repeat(12)));
}

/// A line break inside a reason is written as a space, in whichever part it stands, so the line holds one
/// line feed, its last byte, and its act stands on the line of its reason. A line feed and a carriage return
/// each take one space.
///
/// The case rejects a line that writes its reason's bytes as they come: a reader of lines then finds the
/// act on a line with no head and no tag.
#[test]
fn a_line_break_inside_a_reason_is_written_as_a_space() {
    both_streams_get(&["stop\nfailed", "\r\n", "twice\n"], "stop failed  twice ");
}

/// A reason that leaves room is followed by the act at once, and the line ends at its line feed.
#[test]
fn a_short_reason_is_followed_by_the_act() {
    both_streams_get(&["the port's stop stayed"], "the port's stop stayed");
    both_streams_get(&[], "");
}

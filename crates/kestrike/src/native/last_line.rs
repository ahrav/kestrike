//! The last line of a process that keeps its custody, made in storage of its writer's frame.
//!
//! A process that parks behind a stop that is not shown writes one line, and asks the allocator for nothing
//! on the way to it: a refused allocation would end the process in the place of its line and its park. The
//! line states a reason, whose length its writer does not bound, and behind it the act that its reader owes.
//!
//! The invariants this module owns:
//!
//! - THE ACT STANDS: the line holds its tag, its head, its act and its line feed whole, whatever the
//!   reason's length. The reason between them is cut, at a character's boundary, to what the room leaves.
//! - ONE LINE: whatever the reason holds, the line feed that ends the line is the only line break the
//!   reason adds to it. A line feed and a carriage return inside the reason are each written as a space, so a
//!   reader of lines finds the act on the line of its reason.

/// Makes in `room` the line `tag`, `head`, the parts of `reason`, the parts of `act` and a line feed, and
/// returns it twice: from behind the tag, for a stream whose lines carry no tag, and whole. The reason is
/// cut at the boundary of a character where the room less the act and the line feed ends, and no part
/// behind the cut is written, also where the cut left room for it; the tag, the head, the act and the line
/// feed stand whole (THE ACT STANDS). Each line feed and each carriage return of the reason is written as a
/// space (ONE LINE). The call asks the allocator for nothing.
///
/// # Panics
///
/// Where `room` does not hold `tag`, `head`, `act` and a line feed: its caller sizes it for them.
pub fn last_line<'a>(
    room: &'a mut [u8],
    tag: &str,
    head: &str,
    reason: &[&str],
    act: &[&str],
) -> (&'a [u8], &'a [u8]) {
    let behind = act.iter().map(|part| part.len()).sum::<usize>() + 1;
    assert!(
        tag.len() + head.len() + behind <= room.len(),
        "the room holds the line's tag, head, act and line feed"
    );
    let reason_end = room.len() - behind;
    let mut end = 0;
    let mut put = |part: &str, limit: usize| {
        let mut fits = part.len().min(limit - end);
        while !part.is_char_boundary(fits) {
            fits -= 1;
        }
        room[end..end + fits].copy_from_slice(&part.as_bytes()[..fits]);
        end += fits;
        fits == part.len()
    };
    put(tag, reason_end);
    put(head, reason_end);
    let _ = reason.iter().all(|part| put(part, reason_end));
    for part in act.iter().chain(&["\n"]) {
        put(part, usize::MAX);
    }
    // The reason stands between the head and the act. Each byte that is replaced is a character of its own,
    // so the line stays the text it was.
    for byte in &mut room[tag.len() + head.len()..end - behind] {
        if matches!(*byte, b'\n' | b'\r') {
            *byte = b' ';
        }
    }
    let line = &room[..end];
    (&line[tag.len()..], line)
}

#[cfg(test)]
#[path = "last_line_tests.rs"]
mod tests;

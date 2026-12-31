# 2026-12-31. A record's name with a long s for the displaced suffix's `s` is refused

`check_record_name` of `crates/kestrike/src/bind/mappings.rs` refuses a
name that ends in `.displaced` once each long s (U+017F) in it is read
as an `s`, as `backup.di<U+017F>placed` does, beside the names it
refused. This amends two entries of [Decisions](../DECISIONS.md): the
entry of 2026-12-15 that opens "A record's name differs from every
record's staging name", for its match, and the entry of 2026-12-21
that opens "The record write for a caller that replaces the file it
read publishes by an exchange with the record's name", for its
sentence "`check_record_name` refuses a name whose ASCII bytes end in
`.displaced`, by the match it applies to `.tmp`". Every other word of
both entries stands.

The match of 2026-12-15 passes over each byte outside ASCII, so it
reads a character that is inserted into the suffix and misses one that
stands in a letter's place. Unicode's case folding maps one character
outside ASCII to a letter of `.displaced`: the long s, to `s`. A
directory that folds case by that rule, as a Linux directory with the
case-folding attribute does, resolves `backup.di<U+017F>placed` to the
entry at `backup.displaced`. A record written under that spelling
stood at the displaced name of the record `backup`: the next write for
a caller that replaces the file it read refused over it, or the
watermark log's reload judged it as the file a conversion displaced.

What a caller sees: each record writer, `FileLog::new` and
`FileLog::in_dir` refuse such a name `InvalidInput` ahead of the first
step, as they refuse `backup.displaced`, and the entries at the name
and at its staging name stand. The text holds the name and the suffix
and reads "the displaced suffix once each long s (U+017F) is read as
the s that a case-folding directory equates it with, which is reserved
for the entry a record write displaced". The provision's refusal of a
file whose name the record writer reserves (`Unplaced::Staging` of
`crates/kestrike/src/host/provision.rs`) takes such a name by the same
function, under its standing words.

What stays as it was. The staging suffix `.tmp` holds no letter that a
character outside ASCII folds to, and `staged_record` reads it as it
did, with the same byte offsets, so no sweep lists or removes another
entry. A name that is no UTF-8 holds no character to fold and is read
by its bytes alone. A name that holds the suffix's letters short of its
end, with an `s` or a long s, is a record's name.

Limits. The rule covers Unicode's case folding. A directory that
equates names by another table can resolve a further spelling to a
displaced entry: one that compares names by their uppercase forms maps
the dotless i (U+0131) to `I`, and this rule does not read it. The
cases hold the function's match of the bytes; no case runs on a
directory that folds case.

# 2026-12-31. A lookup of the control text refuses seven further source forms, counts a declaration by the compiler's tokens, and leaves two forms as they are read

The lookups of `crates/kestrike-tools/src/control_text/`, through which
`verify-receipts admit` takes the test of a workspace record, answered
for source forms in which the build holds another text or none. Each
form below was read against `rustc 1.99.0 --edition 2024` on its
smallest file, and the reader now answers as that compiler does or
refuses. This is a change to what the tool checks, under the entry of
2026-11-27 on what a port keeps. The committed catalog holds none of
the forms, so the admission credits the records it credited.

## What a lookup now refuses

1. **A bare name of the generated include that the including file's own
   code holds elsewhere.** The call of `src/tools/mod.rs` names
   `include`, `concat` and `env` with no path, and the compiler gives a
   bare name to the file's own macro of that name. A read refuses that
   file, with the word and its line, where its code holds one of the
   three identifiers at another place than a call of its list, or
   `macro_use` or `macro_escape` at any place (`rebound` of
   `generated.rs`). The read is of tokens and resolves no name: a raw
   identifier counts, and a word in a comment, a literal or a lifetime
   does not. The cost: a later change that writes such a word in that
   file for another purpose, as `std::env::var`, meets the refusal and
   moves the code to another file. The rooted call of `tests/tools.rs`
   names no macro that its file can rebind.
2. **An including file that another package's root reaches.** The list
   an include stands for is written by the compiled package's build
   script. A walk reads a module file for the package of the root it
   starts from, and refuses an including file of a tools package that
   is another one, as where a `path` attribute names it
   (`spliced_for` of `generated.rs`).
3. **A sibling file that opens with an inner attribute.** The compiler
   refuses an inner attribute in an included file, wherever its include
   stands. The splice refuses, with the sibling's path, a sibling whose
   first token is `#` and `!`, in any spacing, or an inner doc comment,
   read behind the interpreter line that the reader blanks
   (`opens_with_inner` of `declarations.rs`).
4. **The last module of an id beside a declaration of it that gives no
   scope.** A declaration that the gate passes and whose file is absent
   is one of the build's. Beside it a lookup refuses the last module as
   declared twice, with the file that holds the declarations
   (`compiled_once` of `walk.rs`). A lone declaration with no file
   reaches no scope, as before.
5. **A module beside a header that the reader of a line's start does
   not take.** A header that opens no line, behind another item or a
   closing brace, and one whose `mod` U+200E or U+200F parts from its
   name, is a declaration of the build from which the walk reads no
   scope (`Declaration::Unseen`, found by the tokens of
   `header_places` of `items.rs`). It counts where the walk's gate
   passes the outer attributes ahead of it, which are read by their
   tokens: a module on the way and the last module are refused as
   declared twice beside one. One such header alone reaches no scope,
   as before.
6. **A constant, or the table, beside a second declaration under the
   name the compiler reads.** A `const` or `static` counts under the
   identifier behind its keyword, across the lexer's blanks, without
   its `r#` and in NFC (`declared` of `cases.rs`). So `static r#NAME`,
   `const r#NAME`, a name behind U+200E and a name that U+212A spells
   are second declarations of the plain constant, which then binds no
   case, and `const r#CASES` is a second table, which leaves the text
   with no one table. A table or a constant under the raw name alone
   stays unread.
7. **An include whose tokens a direction mark parts.** `include`,
   U+200E and `!` are a call to the lexer. The reader's test for an
   include that stays as written reads the lexer's blanks
   (`INCLUDED` of `generated.rs`), so a build that can hold a test
   through such a call no longer reads as one that lacks it.

The fault of a module declared twice names the file in which the second
header's keyword stands. It named the file at the start of that
header's line, which is a sibling's where a sibling that ends in blanks
is spliced ahead of the header.

## What is left as it is read

1. **A macro-made alias of `core`.** The splice takes a sibling by the
   call `::core::include!` in a root whose code spells no
   `extern crate <name> as core;`. A macro whose parameter writes that
   item leaves no such spelling. The compiler refuses the text: a
   macro-expanded `extern crate` cannot shadow a name of the extern
   prelude, and neither can one that an included file holds. So every
   alias that builds is an item of the root's own text, which the
   pattern finds across the lexer's blanks and under the raw name. The
   reader refuses no text for the reason alone that it does not build.
2. **A case table below an interpreter line.** The compiler discards a
   file's first line where it opens with `#!` and the next token is no
   `[`, ahead of its lexer. Nothing on that line opens a comment or a
   literal, and the table below it is the one the build compiles. The
   reader blanks the same line by the same test, so it reads that
   table, below a line that opens a block comment or a string and
   below one that spells a table of its own. A refusal of such a root
   is not restored.

## Reason

Each refused form is a text that a later change could write and for
which an admission would credit a record on a test that the build does
not run. The readers took a macro call, a module header and a
declared name by a pattern over text where the compiler reads tokens.
Where a cure was needed, the read is now of the compiler's tokens: its
white space, its identifier and its comments.

## Limits

1. A function's header that the reader of a line's start does not
   take, behind other code on its line, behind a qualifier or with a
   mark between `fn` and its name, is not counted beside a function of
   its name.
2. An inner attribute behind an item of a scope is passed over as the
   scope's own, though the compiler refuses it there.
3. The blanks between a macro's `!` and its brace in a function's
   signature are read without U+200E and U+200F.
4. A macro that a text above `src/tools/mod.rs` gives one of the three
   names, by a definition ahead of the module's declaration or by
   `macro_use` there, is not read. The seal cases under
   `crates/kestrike-tools/tests/measure/` hold the committed tree.
5. The inner attributes at the head of an inline module whose header
   the line's reader does not take are not weighed, so a pair that such
   an attribute separates is refused though it builds.

## Standing sentences

This decision replaces four sentences of the decision of 2026-12-31
that opens "A lookup of the control text holds its files to the
checkout": the last sentence of its item 2, on a declaration of the
last module whose file is absent, its limit 1, the second sentence of
its limit 4, and its limit 6. It narrows limit 2 of that decision to
the texts above the including file. The first sentence of limit 4 and
limits 3, 5 and 7 of that decision stand.

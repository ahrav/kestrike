# 2026-12-31. A lookup of the control text refuses six further source forms, names one fault's file by its keyword, reads an include and a declaration by the compiler's tokens, and leaves two forms as they are read

The lookups of `crates/kestrike-tools/src/control_text/`, through which
`verify-receipts admit` takes the test of a workspace record, answered
for source forms in which the build holds another text or none. Each
form below was read against `rustc 1.99.0 --edition 2024` on its
smallest file, and the reader now answers as that compiler does or
refuses. This is a change to what the tool checks, under the entry of
2026-11-27 on what a port keeps. The committed catalog holds none of
the forms, so the admission credits the records it credited.

Nine forms were reported. Six are refused: items 1 to 6 below. One is a
fault that named the wrong file: the paragraph behind the items. Two
are left as they are read, each by a decision. Item 7 is none of the
nine and is no refusal: it was met by the search of the readers'
patterns, and it changes what a build reads as.

## What a lookup now refuses

1. **A bare name of the generated include that the including file's own
   code holds elsewhere.** The call of `src/tools/mod.rs` names
   `include`, `concat` and `env` with no path, and the compiler gives a
   bare name to the file's own macro of that name. A read refuses that
   file, with the word and its line, where its code holds one of the
   three identifiers at another place than a call of its list that the
   splice takes, or `macro_use` or `macro_escape` at any place
   (`rebound` of `generated.rs`). The call's own text where the splice
   takes no call, in a macro's input, in a block or behind other code
   on its line, is such a place. The read is of tokens and resolves no
   name: a raw identifier counts, and a word in a comment, a literal or
   a lifetime does not. The cost: a later change that writes such a
   word in that file for another purpose, as `std::env::var`, meets the
   refusal and moves the code to another file. That refusal is the
   reader's policy and no reading of the compiler's, which builds such
   a text. A read refuses the file as well where a `use` of its own
   scope holds a glob, which can bring a macro of any name with no
   spelling of it (`glob` of `generated.rs`). Where the glob brings a
   macro of one of the three names, the compiler turns the text down
   itself, in every edition from 2015 to 2024: the bare call is
   ambiguous (E0659). So for that text the gate agrees with the
   compiler and takes no answer from a build. A glob that brings no
   such macro builds and is refused all the same, by the same policy as
   the word `env`: the reader resolves no name. The rooted call of
   `tests/tools.rs` names no macro that its file can rebind.
2. **An including file that another package's root reaches, and a
   root's list below another root.** The list an include stands for is
   written by the compiled package's build script. A walk reads a
   module file for the package of the root it starts from, and refuses
   an including file of a tools package that is another one, as where
   a `path` attribute names it (`spliced_for` of `generated.rs`). The
   two packages are compared as directories, as the system resolves
   them, and not by the spelling of a path: a path that climbs to the
   tools package from another package is refused, and a path of the
   tools package's own root that climbs out and back is read. The call
   of `tests/tools.rs` names `::core`, which the crate's root alone can
   give to another crate, and the reader asks the including file's own
   text for such an alias. So a walk refuses that list where it reads
   the file as a module of another root, of the same package too: that
   root can write `extern crate self as core;` beside a macro named
   `include`, in a text that the reader of the file never sees.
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
   reaches no scope, as before. The listing walk keeps its own fault
   for a declaration with no file, which names the absent file's place
   and is no count of two.
5. **A module beside a header that the walk counts and does not read.**
   Four kinds of header are declarations of the build from which the
   walk reads no scope (`Declaration::Unseen`, read by its tokens in
   `heads` of `declarations.rs`): one that opens no line, behind
   another item or a closing brace; one in which U+200E or U+200F parts
   `mod` from its name, or the name from its delimiter; an inline one
   whose brace never closes; and one whose name is the module's word in
   a spelling that no listing certifies, as `mod r#gen` is the module
   `gen` where the crate's edition does not reserve the word. Such a
   header counts where the walk's gate passes the outer attributes
   ahead of it, which are read by their tokens: a module on the way and
   the last module are refused as declared twice beside one. One such
   header alone reaches no scope, as before.
6. **A constant, or the table, beside a second declaration under the
   name the compiler reads.** A `const` or `static` counts under the
   identifier behind its keyword, without its `r#` and in NFC, across
   blanks that include the lexer's white space: the reader's blanks
   hold U+001C to U+001F as well, which the lexer does not read as
   white space (`declared` of `cases.rs`). So `static r#NAME`,
   `const r#NAME`, a name behind U+200E and a name that U+212A spells
   are second declarations of the plain constant, which then binds no
   case. `const r#CASES` is a second table, and so is a `static` of the
   name, plain or raw: either leaves the text with no one table. A
   table or a constant under the raw name alone stays unread. The count
   is of the whole text that the table's reader is handed, a nested
   module's among it. A `static` of a constant's name in a nested
   module is legal to the compiler, and its refusal is the reader's
   policy, as for the word `env` in item 1. A keyword counts where the
   declaration's colon follows its name: the `const` of a pointer type
   ahead of a raw name, as `*const r#NAME`, declares nothing.
7. **An include whose tokens a direction mark parts, or that a raw name
   spells.** This item refuses nothing. `include`, U+200E and `!` are a
   call to the lexer, and `::core::r#include!` is the same call: a raw
   identifier is the identifier of its word, on the name and on the
   crate of its path. The reader's test for an include that stays as
   written reads the blanks and the raw names (`INCLUDED` of
   `generated.rs`), so a build that can hold a test through such a call
   no longer reads as one that lacks it, and stands against every other
   build's text.

The fault of a module declared twice names the file in which the second
header's keyword stands. It named the file at the start of that
header's line, which is a sibling's where a sibling that ends in blanks
is spliced ahead of the header. This is a changed diagnostic and no new
refusal.

A module file that its own inner gate takes out of the lookup's build
meets none of the checks of items 1 and 2. Where one of them would
refuse a module file, the splice asks the walk whether the file's own
gate takes it out of the build (`left_out` of `walk.rs`), and refuses
the file where it does not. The gate is asked there and at no other
time: a walk's gate can hold state, as the listing reader's does for an
attribute that it cannot weigh. What a splice refused before this
decision stands for such a file as well.

## What binds that did not

One text. Beside a `const` or a `static` with a raw name behind it, as
`static r#OTHER: u8 = 0;`, a string constant named `r` binds its case.
While a raw name was read as the letter `r`, that constant counted
twice and bound none.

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

The forms of items 2 to 6 are texts that a later change could write and
for which an admission would answer where the build holds another text
or none: the compiler refuses the sibling, the pair of modules and the
pair of declarations in one scope, and reads an including file against
the compiling package's own script. Two refusals are wider than any
build and are the reader's policy, because the reader resolves no
name: a word or a glob of item 1 that the compiler would resolve to
the standard library's macro, and a `static` of a constant's name in a
nested module. The readers took a macro
call, a module header and a declared name by a pattern over text where
the compiler reads tokens. They still read text by patterns. Where a
cure was needed, the pattern now follows the compiler's tokens: blanks
that include its white space, its identifier with or without `r#`, and
its comments.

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
5. The inner attributes at the head of a module whose header the walk
   counts and does not read are not weighed, so a pair that such an
   attribute separates is refused though it builds. This holds for an
   inline module and for a module's file: the walk opens no file for
   such a header, so a file that opens with `#![cfg(any())]` behind
   `fn end() {} mod a;` counts beside a valid inline `mod a`.
6. A plain name behind a `const` or a `static` counts without the
   declaration's colon, as it did before a name was read as a token.
   So a constant beside `type Ptr = *const NAME;` binds no case, though
   the text builds. The refusal is older than this decision.
7. An including file of the tools package that its own root reaches by
   a path that ends in neither the package's name nor the file's, as
   `tools/../tools/mod.rs`, is left as written: its include answers as
   an include, and the build reads as one that can hold the test.
8. A root's list is refused below every other root of its package,
   also one that gives `core` to no other crate and would build the
   list.

## Standing sentences

This decision replaces four sentences of the decision of 2026-12-31
that opens "A lookup of the control text holds its files to the
checkout": the last sentence of its item 2, on a declaration of the
last module whose file is absent, its limit 1, the second sentence of
its limit 4, and its limit 6. It narrows limit 2 of that decision to
the texts above the including file. The first sentence of limit 4 and
limits 3, 5 and 7 of that decision stand.

//! Cases of the header's normal form and of its one definition of the generation. Each pair is
//! held to what a C compiler does with the two texts, by the order of its translation phases, and
//! each row names the reader it rejects.

use super::{GENERATION, read};

/// The pins of `text` behind a line that defines the generation as 6.
fn pins(text: &str) -> Vec<Vec<u8>> {
    let header = format!("#define {GENERATION} 6\n{text}");
    read(header.as_bytes()).expect("the header reads").pins
}

/// A splice, a comment, a line end outside a directive, a run of blanks and the last line's
/// missing line feed each leave a compiler's tokens as they were, and the normal form with them.
#[test]
fn splices_comments_blanks_and_line_ends_outside_directives_leave_the_normal_form() {
    let alike = [
        // A splice joins two lines ahead of every other step: rejects a reader of lines as stored.
        ("#define A 1\n", "#define A \\\n\t1\n"),
        // A comment is one blank, and so is a line end outside a directive: rejects a reader that
        // keeps either.
        ("int a; /* one */ int b;\n", "int a;\nint b;\n"),
        (
            "uint32_t kestrike_version(void);\n",
            "uint32_t\n\tkestrike_version(void);\n",
        ),
        // A comment is gone before a directive's end is found, so one that spans two lines leaves
        // its directive on the first, with the value behind the comment: rejects a reader that
        // cuts the lines first, which ends the directive inside the comment and loses `+ 2`.
        (
            "#define A 1 /* a\n comment */ + 2\n#define B 2\n",
            "#define A 1 + 2\n#define B 2\n",
        ),
        // A line comment hides the rest of its line.
        ("// one\nint a; // two\n", "int a;\n"),
        // The text's end ends its last line: rejects a reader that drops a line with no line feed.
        ("int a;\n#define B 2\n", "int a;\n#define B 2"),
    ];
    for (one, other) in alike {
        assert_eq!(pins(one), pins(other), "{one:?} and {other:?}");
    }
}

/// Two texts that give a compiler other tokens, or other directives, have two normal forms.
#[test]
fn texts_that_a_compiler_takes_otherwise_have_two_normal_forms() {
    let otherwise = [
        // A directive ends at its line's end: rejects a reader that joins every line.
        ("#define A 1\nint b;\n", "#define A 1 int b;\n"),
        // A comment mark inside a literal opens no comment: a reader that opens one there drops
        // the declaration behind it from both texts.
        (
            "char *a = \"/*\"; int b; /* */\n",
            "char *a = \"/*\"; int c; /* */\n",
        ),
        // A comment mark behind `//` opens no comment: a reader that opens one there drops the
        // line between the two marks from both texts.
        ("// /*\nint b;\n// */\n", "// /*\nint c;\n// */\n"),
        // A blank between a macro's name and a parenthesis makes the parenthesis its body: rejects
        // a reader that takes every blank out.
        ("#define F(x) x\n", "#define F (x) x\n"),
        // A literal keeps its blanks.
        ("char *a = \"a  b\";\n", "char *a = \"a b\";\n"),
        // Two lines that change places, and a line that leaves: rejects a reader that compares
        // the lines as a set, and one that compares the lines both texts hold.
        ("#define A 1\n#define B 2\n", "#define B 2\n#define A 1\n"),
        ("#define A 1\n#define B 2\n", "#define A 1\n"),
        // A number that changes with the count of lines kept: rejects a reader of counts.
        ("#define A 1\n#define B 2\n", "#define A 1\n#define B 3\n"),
    ];
    for (one, other) in otherwise {
        assert_ne!(pins(one), pins(other), "{one:?} and {other:?}");
    }
}

/// The generation is the number of the one line that defines it. That line stays a pin in its
/// place with its digits left out, so a header whose number alone moves keeps its pins, and one
/// whose definition moves to another place does not. A reader that takes the line out of the pins
/// reads the last two headers alike.
#[test]
fn the_generation_s_line_stays_a_pin_in_its_place_with_its_digits_left_out() {
    let read = |text: &str| read(text.as_bytes()).expect("the header reads");
    let header = read("int a;\n#  define   KESTRIKE_ABI_VERSION\t12 /* twelve */\nint b;\n");
    assert_eq!(header.generation, 12);
    let masked = b"#define KESTRIKE_ABI_VERSION".to_vec();
    assert_eq!(
        header.pins,
        [b"int a;".to_vec(), masked, b"int b;".to_vec()]
    );
    let moved = read("int a;\n#define KESTRIKE_ABI_VERSION 13\nint b;\n");
    assert_eq!((moved.generation, &moved.pins), (13, &header.pins));
    let placed = read("int a;\nint b;\n#define KESTRIKE_ABI_VERSION 12\n");
    assert_ne!(placed.pins, header.pins);
}

/// The one definition is read inside the header's guard and outside every condition, at 1 and at
/// 4294967295, the least and the greatest number the record's second word holds as a generation.
#[test]
fn the_number_is_read_in_the_header_s_guard_and_outside_every_condition() {
    let read = |text: &str| read(text.as_bytes()).map(|header| header.generation);
    let guarded = "#ifndef K_H\n#define K_H\n#ifdef __cplusplus\nextern \"C\" {\n#endif\n\
                   #define KESTRIKE_ABI_VERSION 1\n#endif\n";
    assert_eq!(read(guarded), Ok(1));
    let bare =
        "#include <stdint.h>\n#include \"more.h\"\n#define KESTRIKE_ABI_VERSION 4294967295\n";
    assert_eq!(read(bare), Ok(4_294_967_295));
}

/// A header the check cannot read is refused with its reason. A compiler reads `06` and `0x6` in
/// another base than ten, and the line of a comment's opening is counted in the text as stored,
/// the spliced lines included.
#[test]
fn a_header_that_cannot_be_read_is_refused_with_its_reason() {
    let one = "no line defines KESTRIKE_ABI_VERSION";
    let form = "its line defines KESTRIKE_ABI_VERSION as no decimal number";
    let refused = [
        ("int a;\n", one),
        ("#define KESTRIKE_ABI_VERSION 06\n", form),
        ("#define KESTRIKE_ABI_VERSION 0x6\n", form),
        ("#define KESTRIKE_ABI_VERSION 6u\n", form),
        ("#define KESTRIKE_ABI_VERSION (6)\n", form),
        ("#define KESTRIKE_ABI_VERSION 6 + 1\n", form),
        ("#define KESTRIKE_ABI_VERSION\n", form),
        (
            "#define KESTRIKE_ABI_VERSION 6\n#define KESTRIKE_ABI_VERSION 7\n",
            "2 lines define KESTRIKE_ABI_VERSION",
        ),
        (
            "#define KESTRIKE_ABI_VERSION \\\n 6\n/* open\n",
            "the comment that line 3 opens is not closed",
        ),
        (
            "#define KESTRIKE_ABI_VERSION 6\nchar a = 'x;\nint b;\n",
            "the literal that line 2 opens is not closed on its line",
        ),
    ];
    for (text, reason) in refused {
        assert_eq!(read(text.as_bytes()), Err(reason.to_owned()), "{text:?}");
    }
}

/// Each other kind of definition of the generation is refused by name: a number outside 1 to
/// 4294967295, a function-like macro alone and beside the plain definition, an `#undef`, and a
/// definition under a condition that is not the header's guard. A reader that takes the first
/// plain definition it finds reads 6 from each of the last eight.
#[test]
fn a_definition_of_the_generation_in_another_kind_is_refused_by_name() {
    let outside = |digits: &str| {
        format!(
            "its line defines KESTRIKE_ABI_VERSION as {digits}, which is no number from 1 to \
             4294967295"
        )
    };
    let under = "its line defines KESTRIKE_ABI_VERSION under a condition that is not the \
                 header's guard";
    let plain = "#define KESTRIKE_ABI_VERSION 6\n";
    let refused = [
        ("#define KESTRIKE_ABI_VERSION 0\n".to_owned(), outside("0")),
        (
            "#define KESTRIKE_ABI_VERSION 4294967296\n".to_owned(),
            outside("4294967296"),
        ),
        (
            "#define KESTRIKE_ABI_VERSION 99999999999999999999999\n".to_owned(),
            outside("99999999999999999999999"),
        ),
        (
            "#define KESTRIKE_ABI_VERSION(x) 6\n".to_owned(),
            "its line defines KESTRIKE_ABI_VERSION as a function-like macro".to_owned(),
        ),
        (
            format!("{plain}#define KESTRIKE_ABI_VERSION(x) 7\n"),
            "2 lines define KESTRIKE_ABI_VERSION".to_owned(),
        ),
        (
            format!("{plain}int a;\n#  undef KESTRIKE_ABI_VERSION\n"),
            "line 3 undefines KESTRIKE_ABI_VERSION".to_owned(),
        ),
        // Under a condition that is no guard, in the guard's other branch, in a first condition
        // that defines no guard, and under a second condition inside the guard.
        (
            format!("#ifdef __cplusplus\n{plain}#endif\n"),
            under.to_owned(),
        ),
        (format!("#if 0\n{plain}#endif\n"), under.to_owned()),
        (
            format!("#ifndef K_H\n#define K_H\n#else\n{plain}#endif\n"),
            under.to_owned(),
        ),
        (format!("#ifndef K_H\n{plain}#endif\n"), under.to_owned()),
        (
            format!("#ifndef K_H\n#define K_H\n#ifdef __cplusplus\n{plain}#endif\n#endif\n"),
            under.to_owned(),
        ),
        // A condition that nothing closes, and an `#endif` that closes none.
        (
            format!("#ifdef A\n{plain}"),
            "the condition that line 1 opens is not closed".to_owned(),
        ),
        (
            format!("{plain}#endif\n"),
            "line 2 belongs to a condition that no line opens".to_owned(),
        ),
    ];
    for (text, reason) in refused {
        assert_eq!(read(text.as_bytes()), Err(reason), "{text:?}");
    }
}

/// A header in a form that a compiler can read otherwise than this reader is refused by name,
/// with the line. In each row a compiler reads code where a reader of comments, blanks and
/// splices alone reads a comment or a blank, so that reader hides the change of `int b` into
/// `int c`, or of the file's name, from the comparison.
#[test]
fn a_form_that_a_compiler_can_read_otherwise_is_refused_by_name() {
    let ends = "line 2 holds a carriage return, and its line ends are line feeds alone";
    let named = "line 2 names a file in another form than #include with one plain name";
    let quote = "line 2 holds a quote directly behind a name or a number";
    let refused = [
        // A carriage return at each line's end, and one inside a line, which ends a directive
        // for a compiler that takes it as a line end.
        ("\r\nint b;\r\n", ends),
        ("#define EMPTY\rint f(void);\n", ends),
        // A trigraph that closes a comment for a compiler that reads trigraphs.
        ("/* a *??/\n/ int b; /* */\n", "line 2 holds a trigraph"),
        // A backslash with a blank behind it, which compilers take as a splice.
        (
            "/* a *\\ \n/ int b; /* */\n",
            "line 2 ends in a backslash with blanks behind it",
        ),
        // A raw string of C++ and a digit separator, each with a quote that opens no literal.
        ("char *a = R\"(a\" /* b)\"; int b; /* */\n", quote),
        ("int a = 1'0 '/*' + b /* */;\n", quote),
        // A directive opened with the other spelling of its mark.
        (
            "%:define KESTRIKE_ABI_VERSION 7\n",
            "line 2 opens a directive with %:",
        ),
        // A header name that holds a comment mark, and each other way to name a file.
        ("#include <a//b.h>\n", named),
        ("#include <a/*b.h>\n#include <c*/d.h>\n", named),
        ("#include MORE\n", named),
        ("#include_next <a.h>\n", named),
        ("#if __has_include(<a//b.h>)\n#endif\n", named),
    ];
    for (text, reason) in refused {
        let header = format!("#define {GENERATION} 6\n{text}");
        assert_eq!(read(header.as_bytes()), Err(reason.to_owned()), "{text:?}");
    }
}

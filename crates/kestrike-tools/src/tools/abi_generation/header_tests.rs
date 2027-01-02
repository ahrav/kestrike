//! Cases of the header's normal form. Each pair is held to what a C compiler does with the two
//! texts, by the order of its translation phases, and each row names the reader it rejects.

use super::{GENERATION, read};

/// The pins of `text` behind a line that defines the generation as 6.
fn pins(text: &str) -> Vec<Vec<u8>> {
    let header = format!("#define {GENERATION} 6\n{text}");
    read(header.as_bytes()).expect("the header reads").pins
}

/// Two texts that give a compiler one sequence of tokens have one normal form.
#[test]
fn texts_that_a_compiler_takes_alike_have_one_normal_form() {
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
        // its directive on the first: rejects a reader that cuts the lines first.
        (
            "#define A 1 /* a\n comment */\n#define B 2\n",
            "#define A 1\n#define B 2\n",
        ),
        // A line comment hides the rest of its line.
        ("// one\nint a; // two\n", "int a;\n"),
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
    ];
    for (one, other) in otherwise {
        assert_ne!(pins(one), pins(other), "{one:?} and {other:?}");
    }
}

/// The generation is the number of the one line that defines it, and that line is no pin.
#[test]
fn the_generation_is_the_one_definition_s_decimal_number_and_no_pin() {
    let header = read(b"int a;\n#  define   KESTRIKE_ABI_VERSION\t12 /* twelve */\nint b;\n");
    let header = header.expect("the header reads");
    assert_eq!(header.generation, 12);
    assert_eq!(header.pins, [b"int a;".to_vec(), b"int b;".to_vec()]);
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
        ("#define KESTRIKE_ABI_VERSION(x) 6\n", one),
        ("#define KESTRIKE_ABI_VERSION 06\n", form),
        ("#define KESTRIKE_ABI_VERSION 0x6\n", form),
        ("#define KESTRIKE_ABI_VERSION 6u\n", form),
        ("#define KESTRIKE_ABI_VERSION (6)\n", form),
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

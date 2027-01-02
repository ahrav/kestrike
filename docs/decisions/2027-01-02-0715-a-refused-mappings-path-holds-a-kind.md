# 2027-01-02. A hosted start's refusal of its mappings path holds a kind beside its sentence

`ConfigError::Mappings` of `crates/kestrike/src/native/hosted/config.rs`
held a `String`, the refusal's sentence. It holds a `MappingsRefusal`:
`kind()` gives a `MappingsKind`, the kind of the check whose error the
start returns, and `sentence()` gives the sentence.

What a caller in Rust changes:

- A caller that built the variant from a string builds a refusal,
  `MappingsRefusal::new(kind, sentence)`.
- A caller that used the payload as a string, by a comparison with a
  string or by a method of `str`, takes `sentence()`. A format of the
  refusal and its `to_string()` give the sentence's text.
- Two errors of one sentence can differ: the refusal's equality compares
  the kind as well as the sentence.
- `MappingsKind` is `#[non_exhaustive]`, so a match on it outside the
  crate keeps a wildcard arm. A later build may add a kind.

What stays:

- Every sentence, byte for byte, and the states in which a start is
  refused.
- The printed forms. The refusal prints as its sentence prints, under a
  width and a precision as well, and its `Debug` form is the sentence's
  own, a quoted string. So `ConfigError`'s line, its `Debug` form and the
  client program's line of a refused start read the same bytes.
- The C interface. The field keeps its number, 109 (`Refused::Mappings`
  in `crates/kestrike/src/native/hosted/boundary/abi.rs`), and its text;
  the C header names no kind.

The invariant: a refusal's kind is the kind of the check whose error the
start returns.

Reason: a service could print the sentence and could decide by it only
by reading its text, which is written for an operator. A kind is a value
that a caller matches.

This decision replaces none.

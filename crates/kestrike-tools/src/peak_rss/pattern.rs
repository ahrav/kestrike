//! Process names match whole. Quantifiers apply to one literal or one positive character class.

use regex::{Regex, RegexBuilder};
use regex_syntax::ast::{Ast, ClassSet, ClassSetItem, LiteralKind, RepetitionKind, parse::Parser};
use std::ffi::OsStr;

use crate::text::Text;

fn item(node: &ClassSetItem) -> bool {
    match node {
        ClassSetItem::Literal(lit) => lit.kind == LiteralKind::Verbatim,
        ClassSetItem::Range(range) => [&range.start, &range.end]
            .iter()
            .all(|lit| lit.kind == LiteralKind::Verbatim),
        ClassSetItem::Union(union) => union.items.iter().all(item),
        _ => false,
    }
}

fn atom(node: &Ast, name: &str) -> bool {
    match node {
        Ast::Literal(lit) => lit.kind == LiteralKind::Verbatim,
        Ast::ClassBracketed(class) => {
            // A leading '-' or ']' parses as a literal but falls outside the admitted class syntax.
            !class.negated
                && !name[class.span.start.offset + 1..].starts_with(['-', ']'])
                && matches!(&class.kind, ClassSet::Item(set) if item(set))
        }
        _ => false,
    }
}

fn term(node: &Ast, name: &str) -> bool {
    match node {
        Ast::Repetition(rep) => {
            rep.greedy
                && matches!(
                    rep.op.kind,
                    RepetitionKind::ZeroOrOne
                        | RepetitionKind::ZeroOrMore
                        | RepetitionKind::OneOrMore
                )
                && atom(&rep.ast, name)
        }
        _ => atom(node, name),
    }
}

pub(super) fn compile(word: &OsStr) -> Result<Regex, String> {
    let diagnostic = |kind: &str, part: &str| {
        format!(
            "peak-rss: {kind} NAME {}: {part}",
            Text::from_os(word).repr()
        )
    };
    let refused = |part: &str| diagnostic("unsupported", part);
    let name = word.to_str().ok_or_else(|| refused("not UTF-8"))?;
    let tree = Parser::new()
        .parse(name)
        .map_err(|e| refused(&e.kind().to_string()))?;
    let nodes = match &tree {
        Ast::Concat(seq) => seq.asts.as_slice(),
        node => std::slice::from_ref(node),
    };
    if let Some(node) = nodes.iter().find(|n| !term(n, name)) {
        let span = node.span();
        return Err(refused(
            &Text::from(&name[span.start.offset..span.end.offset]).repr(),
        ));
    }
    RegexBuilder::new(&format!(r"\A(?:{name})\z"))
        // Successive atoms add compile memory even when the expression stays in the admitted grammar.
        .size_limit(usize::MAX)
        .build()
        .map_err(|e| diagnostic("cannot compile", &e.to_string().replace('\n', " ")))
}

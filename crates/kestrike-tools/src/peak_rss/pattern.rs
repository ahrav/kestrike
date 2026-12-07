//! Process names match whole. Quantifiers apply to one literal or one positive character class.

use regex::Regex;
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
            !class.negated
                && !name[class.span.start.offset + 1..].starts_with(['-', ']'])
                && matches!(&class.kind, ClassSet::Item(set) if item(set))
        }
        _ => false,
    }
}

pub(super) fn compile(word: &OsStr) -> Result<Regex, String> {
    let refused = |part: &str| {
        format!(
            "peak-rss: unsupported NAME {}: {part}",
            Text::from_os(word).repr()
        )
    };
    let name = word.to_str().ok_or_else(|| refused("not UTF-8"))?;
    let tree = Parser::new()
        .parse(name)
        .map_err(|e| refused(&e.kind().to_string()))?;
    let nodes = match &tree {
        Ast::Concat(seq) => seq.asts.as_slice(),
        node => std::slice::from_ref(node),
    };
    for node in nodes {
        if !(atom(node, name)
            || matches!(node, Ast::Repetition(rep) if rep.greedy
            && !matches!(rep.op.kind, RepetitionKind::Range(_)) && atom(&rep.ast, name)))
        {
            let span = node.span();
            return Err(refused(
                &Text::from(&name[span.start.offset..span.end.offset]).repr(),
            ));
        }
    }
    Regex::new(&format!(r"\A(?:{name})\z")).map_err(|e| refused(&e.to_string().replace('\n', " ")))
}

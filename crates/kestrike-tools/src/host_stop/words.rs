//! A sentence of the checks is a [`Text`] composed of pieces in order, so a decoded name that holds a
//! lone surrogate stands in it as that code point; a list stands as Python's `repr` of the sorted list.

use super::number::Number;
use crate::text::Text;

/// `sentence!(a, b, ...)` is the [`Text`] of its pieces in order; a [`Number`] stands as its
/// `Display` writes it.
pub(crate) use crate::text::text as sentence;

/// Python's `repr` of the sorted list of `items`.
pub(crate) fn sorted_texts<'a>(items: impl IntoIterator<Item = &'a Text>) -> String {
    let mut items: Vec<&Text> = items.into_iter().collect();
    items.sort();
    let shown: Vec<String> = items.iter().map(|item| item.repr()).collect();
    format!("[{}]", shown.join(", "))
}

/// Python's `repr` of the sorted list of `numbers`, no two of which are equal.
pub(crate) fn sorted_numbers(numbers: &[Number]) -> String {
    let mut numbers = numbers.to_vec();
    numbers.sort_by(|a, b| a.partial_cmp(b).expect("a finite number orders"));
    let shown: Vec<String> = numbers.iter().map(Number::to_string).collect();
    format!("[{}]", shown.join(", "))
}

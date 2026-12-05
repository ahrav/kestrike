`items` of `quint/standbys_check.py`, which splits `quint/standbys.qnt`
and `quint/tenure.qnt` into the items a case's instance keeps or drops,
refuses a model that holds a string or a block comment with no end, and
one whose string or block comment continues onto any nonblank line that
is not indented past two spaces. That covers more than the lines that
gave a wrong instance: a closing line, an unindented line and a line
before the module's first item refuse too, as does a block comment
above the `module` line that runs over unindented lines.
Reason: a string or a comment that reached a doc comment or an item's
opening line was split between two items, so an instance could keep
its opening and drop its end and no longer parse; only those two kinds
of line gave that fault. The rule names every line outside a body
because one sentence then holds for the whole text: no doc comment,
opening line or closing line begins inside a string or a comment, and
the line that starts with `  }` closes its item's brace as the layout
rule says. The narrower rule would keep a second reading of the
closing line, whose leading `}` is text when a comment reaches it. The
cost is a refusal, by name and with the line, of layouts that Quint
accepts and that sliced right, such as `  } */ }` behind `    1 /* one`;
a line comment or a comment that ends on its own line writes the same.
The two committed models hold no block comment and no string over two
lines, and every case's instance is byte for byte what it was.

The strict form of the runbook, by construct. A construct of Markdown that no row reads is outside the form.

| Construct | Verdict |
| --- | --- |
| A line end | Read: a line feed, a carriage return ahead of one and a carriage return alone each end a line. Inside a paragraph it is a soft line break. |
| A byte outside printable ASCII; a tab | Refused. |
| `\`, `&`, `<`, `>`, `~`, `!`, `?`, `@` and `^`, in a code span too | Refused: they write a backslash escape, a character reference, raw HTML and an HTML block, an autolink, a block quote, strikethrough, a tilde fence and an image; `@` writes an address or a mention that a renderer links, `^` a footnote and `?` a query. |
| `$` and `%` outside a code span | Refused: a renderer reads `$` as the mark of a formula, and `%` writes an escape in a link's destination. |
| A blank at a line's end | Refused: a hard line break. |
| Two blanks in a row in a line's text, outside a code span | Refused: a page shows them as one. |
| A heading | Read: line 1, `# ` and a title, and a step's heading, `### Step N: Title` at column 1 with N counted from 1. A heading's text is plain and holds no `#`. Refused: every other line whose text opens with `#`, behind blanks or behind a list marker. |
| A setext underline; a thematic break; a table's delimiter with no vertical bar | Refused: a line that holds `-`, `=`, `*` or `_` alone, or `-` and `:` alone, the text behind a list marker too; and `=` and `_` outside a code span. |
| A table | Read ahead of the first step, with an empty line ahead of it and behind it: a head of plain cells, a delimiter line of `---` cells, and rows of the head's count of cells, each line with one blank each side of each vertical bar and text in each cell. The first table is the header table: it opens behind line 1 and empty lines alone, it alone stands under the head of `Row` and `Content`, and each row's name is plain and stands once. Refused: a vertical bar anywhere else, in a code span too. |
| A paragraph | Read: lines at the margin between the header table and the first step, and the lines of an item. |
| A list item | Read: an item line, `- **Label:** text`, at column 1 of a step, its label a letter and then letters, digits, blanks and `-`, with no blank last, and once in the step; and a nested item, `- text` or `N. text`, whose marker stands at the column of an open item's text, a numbered one counted from 1 in its list. Refused: the markers `*`, `+` and `N)`, a number with a leading zero or more than nine digits, a marker with other than one blank and its text behind it, a heading or a second marker behind a marker, and a marker at the margin that opens no item line. |
| A further line of an item | Read at the column of an open item's text, 2 for an item line's and the marker's column and width for a nested item's: at the innermost column where it goes on with the line above it, and at any open column behind an empty line. Refused: a line at any other indent, which a page can show as indented code or under another item; an indented line outside an item; a line at a step's margin that is no item line; and a further line of an Effect item. |
| Indented code; fenced code | Refused: by the rows of a further line, of a code span and of `~`. |
| A code span | Read: one backtick a side, on one line, its text opening and ending with no blank. Its text is read as it stands. Refused: two backticks in a row, which also open a fence, a backtick with no second one on its line, and a code span in a link's text. |
| Emphasis and strong text | Read: `**text**` on one line, each pair set against its text. Refused: every other `*`. |
| A link | Read: `[text](destination)` with plain text, which may run over a line end of its paragraph, and a destination of letters, digits, `.`, `-`, `/` and `#`. Refused: every other `[` and `]` outside a code span, so a link's title, a reference link, a link reference definition and a footnote; and `://` and `www.` outside a code span. |
| A brace outside a code span | Refused: a role slot is a name in braces inside a code span. |
| A text the reader reads | A heading's text, an Effect item, the names of the header table's rows and its rows `Revision` and `Highest effect and overlays` hold no backtick, `*`, `[` or `]`, and an Effect item is one line of capitals, digits, `-`, `,` and blanks. |

The text the readiness check holds to plain form (`unspanned` in
`scripts/readiness.py`) carries the letter `x` in place of each code
span, where it joined the texts on the two sides of a span with nothing
between them. An anchor behind a span that leads its line now leads
nothing: in the README's form, in the text of a runbook with a mild
header and on a line that names a source file. The texts on the two
sides of a span also form no link and end no label together, so a line
whose `][`, `](`, `![` or `]:` stands only once a span is taken out is
read, where it was refused. This corrects one clause of
`docs/decisions/2026-12-04-2044-a-label-end-inside-a-code-span-counts-beside-one-outside.md`,
which kept that refusal for `]:`; the reading of `]:` outside the spans
stays beside the one inside a span. Reason: the page shows a span as
code between the two texts, so an anchor behind it leads no line and
the brackets on its two sides do not meet. The join read a class name
that such an anchor splits as mild, and held the README in its form over
an anchor the scan does not record. Taking the anchor alone out of the
join would keep the other false joins, each a refusal the page gives no
cause for, and one letter gives every user of the text the page's
reading. The admission it widens is of lines on which no page reads a
link or a definition, as the entry it corrects states.

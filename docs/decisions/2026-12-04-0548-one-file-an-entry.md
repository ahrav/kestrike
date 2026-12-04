A decision is recorded as one new file,
`docs/decisions/YYYY-MM-DD-HHMM-<slug>.md`, named by its UTC time, and a head
leaves `docs/DECISIONS.md` as `main` holds it. `scripts/fold-decisions.py`
writes the record at a landing: the text that stood ahead of the first fold,
byte for byte, then one bullet for each entry file in the order of the file
names, then a last line that counts the standing lines and gives their
SHA-256. An entry file does not change after its landing; a correction is a
new entry file that names the entry it corrects. Reason: every head appended
to the one file, so each landing put every other open head in conflict with
`main` and cost it a merge and a new review, while two heads that add two
files merge clean. The bullets stand behind the standing text and not among
its entries by time, so no fold moves a line that stood. The last line pins
the standing text because the fold reads a work tree and no history: a record
that a hand changed would otherwise fold without a word.

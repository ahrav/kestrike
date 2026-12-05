"""The runbook index under readiness.py check, over an index, runbooks and sources under a temp root.

The cases cover the index pin and the alarm cross-check, an entry's shape, status, rungs and rehearsal,
the README sections and anchors a runbook links, the action sources an entry anchors and their digests,
the effect a runbook's header states, the scan that reads heading anchors, the production sources a
runbook cites and the inventory of the files git tracks."""

from readiness_tests.support import *


class Runbooks(RunbookCase):
    def test_the_index_is_judged_from_the_bytes_its_pin_covers(self):
        slug = SLUG
        record, ctx = self.pair(entry())
        self.assertEqual(rd.check(record, ctx)["runbooks"], {slug: "DRAFT"})
        ctx["files"]["runbooks_sha256"] = indexed([entry(**rehearsed(self.body))])
        self.refused(record, "pin runbooks_sha256 is not the SHA-256 of docs/runbooks/failover/index.json", ctx)
        for version in ("true", "2.0", "1", "3"):
            self.refuse("the index is not", index=EMPTY_INDEX.replace(b'"version": 2', b'"version": %s'
                                                                      % version.encode()))
        self.refuse("runbook index repeats an object key",
                    index=EMPTY_INDEX.replace(b'"version": 2,', b'"version": 2, "version": 2,'))

    def test_an_absent_index_reads_empty_and_a_pin_of_an_absent_index_is_refused(self):
        unpinned = edited(lambda r: r["pins"].update(runbooks_sha256=None))
        report = rd.check(unpinned, state(files={"runbooks_sha256": None}))
        self.assertEqual(report["runbooks"], {})
        self.assertEqual(report["open"]["runbooks"][:2], [
            "pin runbooks_sha256 is null, so the record pins no docs/runbooks/failover/index.json",
            "the runbook index holds no entry"])
        self.refused(BASE, "pin runbooks_sha256 names docs/runbooks/failover/index.json, which is absent",
                     state(files={"runbooks_sha256": None}))

    def test_an_absent_alarm_catalog_lists_monitors_open_and_skips_the_cross_check(self):
        report = self.check(entry(alarms=["any-alarm"]))
        self.assertEqual(report["alarm_cross_check"], "skipped: the alarm catalog is absent")
        self.assertIn("the alarm catalog is absent, so the alarm cross-check is skipped", report["open"]["monitors"])
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT"})

    def test_a_paging_slug_with_no_index_entry_is_refused(self):
        alarms = alarm_catalog(("hold-device", "page", "RB-missing"),
                               ("hold-recorded", "ticket", SLUG))
        self.refuse("page alarm hold-device names runbook RB-missing, which has no index entry",
                    entry(alarms=["hold-recorded"]), alarms=alarms)
        named = alarm_catalog(("hold-device", "page", SLUG), ("hold-recorded", "ticket", SLUG))
        self.assertEqual(self.check(entry(alarms=["hold-device", "hold-recorded"]), alarms=named)["runbooks"],
                         {SLUG: "DRAFT"})

    def test_an_unpinned_alarm_catalog_keeps_the_runbooks_gate_open(self):
        slug = SLUG
        alarms = alarm_catalog(("hold-device", "page", slug))
        verified = entry(alarms=["hold-device"], **{**rehearsed(self.body), "rungs": ["tabletop", "isolated-live"]})
        self.assertEqual(self.check(verified, alarms=alarms)["open"]["runbooks"], [STANDING])
        self.assertEqual(self.check(verified, alarms=alarms, pin_alarms=False)["open"]["runbooks"], [
            "pin alarms_sha256 is null, so the rows these entries answer are unpinned", STANDING])

    def test_an_entry_naming_an_unknown_alarm_is_refused(self):
        alarms = alarm_catalog(("hold-device", "page", SLUG))
        self.refuse(f"runbook {SLUG} names unknown alarms ['no-such-alarm']",
                    entry(alarms=["no-such-alarm"]), alarms=alarms)

    def test_a_runbook_edited_after_verification_reads_stale_and_exits_clean(self):
        cited = edited(lambda r: item(r, "runbook-coverage").update(source=f"runbook:{SLUG}"))
        record, ctx = self.pair(entry(**rehearsed(self.body)), record=cited)
        self.assertEqual(rd.check(record, ctx)["runbooks"], {SLUG: "VERIFIED"})
        (self.root / RUNBOOK).write_bytes(self.body + b"An edited step.\n")
        report = rd.check(record, ctx)
        self.assertEqual(report["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: {RUNBOOK} changed after its verified_sha256 was "
                      "recorded", report["open"]["runbooks"])

    def test_a_lift_with_every_alarm_runbook_verified_is_left_to_the_judge_until_a_runbook_reads_stale(self):
        slug = SLUG
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        live = {**rehearsed(self.body), "rungs": ["tabletop", "game-day"]}
        record, ctx = self.pair(entry(alarms=["hold-device"], **live),
                                alarms=alarm_catalog(("hold-device", "page", slug)), record=lifted)
        self.assertNotIn("runbooks", rd.check(record, ctx)["open"])
        unlifted, _ = self.pair(entry(alarms=["hold-device"], **live),
                                alarms=alarm_catalog(("hold-device", "page", slug)))
        self.assertEqual(rd.check(unlifted, ctx)["open"]["runbooks"], [STANDING])
        (self.root / RUNBOOK).write_bytes(self.body + b"An edited step.\n")
        self.refused(record, f"gate runbooks is lifted while runbook {slug} is STALE", ctx)

    def test_an_edit_of_a_readme_section_a_runbook_links_reads_its_entry_stale(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        shared = ("# Runbooks\n\n## Shared observations\n\n### Editing the directory file\n\nStep one.\n\n"
                  "### Reading a store record\n\nRead it.\n\n## Parameters\n\nNone.\n")
        readme.write_text(shared)
        body = self.body + b"Edit it as [the README states](README.md#editing-the-directory-file).\n"
        (self.root / RUNBOOK).write_bytes(body)
        section = b"### Editing the directory file\n\nStep one.\n\n"
        verified = {**rehearsed(body), "verified_sha256": rested(body, section)}
        # The rehearsal exercised the runbook and the shared step it links, so the digest covers both.
        self.assertEqual(self.check(entry(**verified))["runbooks"], {SLUG: "VERIFIED"})
        self.assertEqual(self.check(entry(**rehearsed(body)))["runbooks"], {SLUG: "STALE"})
        readme.write_text(shared.replace("Read it.", "Read it twice."))
        self.assertEqual(self.check(entry(**verified))["runbooks"], {SLUG: "VERIFIED"})
        readme.write_text(shared.replace("Step one.", "Step one, then step two."))
        report = self.check(entry(**verified))
        self.assertEqual(report["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: {RUNBOOK} or the {rd.RUNBOOKS}README.md sections it links "
                      "['editing-the-directory-file'] changed after its verified_sha256 was recorded",
                      report["open"]["runbooks"])
        readme.write_text(shared.replace("### Editing the directory file", "### Editing the directory"))
        self.assertIn(f"runbook {SLUG} is STALE: it links {rd.RUNBOOKS}README.md sections "
                      "['editing-the-directory-file'], which the README no longer holds",
                      self.check(entry(**verified))["open"]["runbooks"])
        # The address in a tag's `href` resolves without the line feed inside it, which a browser drops. So the
        # name README.md with a line feed inside it, as a character reference or as written, cites the whole
        # README: the digest covers it, and an edit anywhere in it reads the entry stale.
        for link in (b'Edit it as <a href="README.m&#10;d#editing-the-directory-file">the README</a> states.\n',
                     b'Edit it as <a href="README.m\nd#editing-the-directory-file">the README</a> states.\n'):
            with self.subTest(link):
                readme.write_text(shared)
                body = self.body + link
                (self.root / RUNBOOK).write_bytes(body)
                verified = {**rehearsed(body), "verified_sha256": rested(body, shared.encode())}
                self.assertEqual(self.check(entry(**verified))["runbooks"], {SLUG: "VERIFIED"})
                self.assertEqual(self.check(entry(**rehearsed(body)))["runbooks"], {SLUG: "STALE"})
                readme.write_text(shared.replace("Read it.", "Read it twice."))
                self.assertEqual(self.check(entry(**verified))["runbooks"], {SLUG: "STALE"})
        (self.root / RUNBOOK).write_bytes(self.body)
        # A DRAFT entry records no digest, so an edit of the README changes nothing it reads.
        self.assertEqual(self.check(entry())["runbooks"], {SLUG: "DRAFT"})

    def test_a_link_to_a_readme_anchor_resolves_only_while_the_readme_keeps_its_form(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        form = "resolve only while the README keeps the form its rules for changing a runbook state"

        def unresolved(shared, link, anchor, why, refusal=None, text="Edit it as [the README]({}) states.\n"):
            """Assert that the entry of a runbook linking `link`, in the sentence `text`, reads STALE for `anchor`
            with the reason `why` over the README text `shared`, under the digest over the whole README, and that
            `digest` refuses it in the words `refusal`, or `why`."""
            body = self.body + text.format(link).encode()
            (self.root / RUNBOOK).write_bytes(body)
            readme.write_text(shared)
            report = self.check(entry(**{**rehearsed(body), "verified_sha256": rested(body, shared.encode())}))
            self.assertEqual(report["runbooks"], {SLUG: "STALE"})
            self.assertIn(f"runbook {SLUG} is STALE: it links {rd.RUNBOOKS}README.md sections ['{anchor}'], which "
                          f"{why}", report["open"]["runbooks"])
            with mock.patch.object(rd, "ROOT", self.root), redirect_stderr(io.StringIO()) as err:
                self.assertEqual(rd.main(["digest", RUNBOOK]), 2)
            self.assertIn(f"['{anchor}'], which {refusal or why}", err.getvalue())

        plain = ("# Runbooks\n\n### Editing the directory file\n\nStep one.\n{}Step two.\n\n"
                 "### Reading a store record\n\nRead it.\n")
        # The page shows the line `### Hidden` of each block as text or code, or shows a heading the scan hides: a
        # raw HTML block runs to its closing tag or to the next empty line, at the head of a line or behind a list
        # marker (a lone tag opens one after an empty line); a list item's fence opens on its marker line and
        # closes where the item ends; a comment that opens after text hides what follows it from the scan alone.
        # The page also shows what stands behind the `-->` that ends a comment block as raw HTML, on a line the
        # scan leaves out, so a tag there carries an anchor the scan does not count.
        # The scan's headings and anchors are then not the page's, so no anchor of the README resolves.
        for block in ("<pre>\n### Hidden\n</pre>\n", "<div>\n### Hidden\n</div>\n", "</div>\n### Hidden\n\n",
                      '\n<a id="note">\n### Hidden\n</a>\n', '\n<a id="note" title="a>b">\n### Hidden\n</a>\n',
                      "\n<A id='note'>\n### Hidden\n</A>\n", "<details open>\n### Hidden\n</details>\n",
                      "  <script>\n### Hidden\n</script>\n", "<?php\n### Hidden\n?>\n",
                      "<!DOCTYPE html\n### Hidden\n>\n", "- <pre>\n  ### Hidden\n  </pre>\n",
                      "1. <div>\n   ### Hidden\n\n", "- ```\n  ### Hidden\n  ```\n", "- ~~~\n  ### Hidden\n  ~~~\n",
                      "- Step:\n  ```\n  code\n\nA paragraph.\n\n```\n### Hidden\n```\n",
                      "A note. <!--\n### Hidden\n-->\n", "A note, written `<!--`.\n### Hidden\n-->\n",
                      '<!--\nnote\n--> <a id="note"></a>\n', '<!--\nnote\n--> <h2 id="note">Spoof</h2>\n',
                      # A comment opener or a run of three backticks or tildes off the first column is outside
                      # the form inside a fenced block and a code span too.
                      "```\necho '<!--'\n```\n", "~~~\necho '```'\n~~~\n", "Write `` ``` `` to open one.\n",
                      "Write ``~~~`` to open one.\n"):
            with self.subTest(block):
                self.assertFalse(rd.sectioned(plain.format(block)))
                unresolved(plain.format(block), "README.md#editing-the-directory-file",
                           "editing-the-directory-file", form)
        # A fence and a comment at the first column are blocks the scan reads as the page does, whatever they
        # hold, a tag ahead of a comment's `-->` and `-->` with a tag behind it on a fenced line included; text
        # without `<` behind the `-->` that ends a comment block shows no anchor; a closed anchor that leads its
        # line opens no block; and a code span shows a tag as text. The digest then covers the linked section
        # alone.
        body = self.body + b"Edit it as [the README](README.md#editing-the-directory-file) states.\n"
        (self.root / RUNBOOK).write_bytes(body)
        for block in ("```sh\n### Hidden\n<shard> # x\n```\n", "~~~~\n### Hidden\n~~~~\n",
                      "<!--\n### Hidden\n<b>\n-->\n", '\n<a id="more"></a>\n#### More\n\n',
                      '\n- <a name="more" ></a> A note.\n\n',
                      "Read `shard#<shard>` and ``a ` <b>`` of it.\n", "<!-- a note -->\n",
                      "<!--\nnote <b>\n<i> --> the end\n", "```\na --> <b>\n```\n",
                      # A line the scan pairs no span on is outside the form for a `<` alone, and a run of
                      # such lines ends at a blank line, at a fenced block and at a comment block.
                      "A span `that\nwraps` holds no tag.\n", "A span `that\nwraps.\n\nRead `shard#<shard>` of it.\n",
                      "A span `that\n```\nls\n```\nRead `shard#<shard>` of it.\n",
                      "A span `that\n<!--\nnote\n-->\nRead `shard#<shard>` of it.\n",
                      # Behind the last span of a line no span opens, so a link of another form there
                      # leaves the line read.
                      "Read `shard#<shard>` of it, as [the note][note] states.\n",
                      # A link of another form stands ahead of no span behind the blank line that ends its
                      # run of lines.
                      "See [the note][note].\n\nRead `shard#<shard>` of it.\n"):
            with self.subTest(block):
                shared = plain.format(block)
                readme.write_text(shared)
                section = shared[shared.index("### Editing"):shared.index("### Reading")].encode()
                verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, section)})
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"})
                readme.write_text(shared.replace("Read it.", "Read it. Again."))
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"})
                readme.write_text(shared.replace("Step two.", "Step two. Again."))
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "STALE"})
        # A heading whose anchor the page forms another way, or an anchor the scan does not count, can give a
        # linked anchor to another place than the scan's: markup in a heading, a heading underlined with `=` or
        # `-`, a heading behind a quote or list marker, a tag with an `id` in the middle of a line, an anchor
        # written another way than the one the scan records.
        for first in ("## <em>Tar</em>get", "## _Target_", "## Target &amp;", "## ![Target](mark.png)",
                      "## [Target][t]", "## Target\\!", "## Tar`g`et", "## :dart: Target", "## Target  twice",
                      "## Target\ttwice", "Target\n======", "Target\n---", "> ## Target", "- ## Target", "1. # Target",
                      "> Target\n> ======", "> Target\n> ---", ">Target\n>=", "10. Target\n    ======",
                      "- Target\n  -", "10. Step\n\n    ## Target", "\t## Target", "Some <h2>Target</h2> text.",
                      'Some <span id="target">text</span>.', 'Some <a name="target"></a> text.',
                      'A \\`<b id="target">x</b>\\` b.', '`a` <i id="target">x</i> `b`',
                      '<a id="x"></a> Some <i id="target">text</i>.', "x < y", "## T\u0130rget", "## Target\u00a0x",
                      # An anchor behind a code span leads no line, so the scan records none for it.
                      '- `flag` <a id="target"></a>',
                      '<a class="x" id="target"></a>\n## One', "<a id='target'></a>\n## One",
                      '<a id="one" name="target"></a>\n## One', '<a id="one"></a><a id="target"></a>\n## One',
                      '<a id=target></a>\n## One', '<a id="target"></a\n>\n## One',
                      '<a id="one" title=\'a note\'></a>\n## One',
                      "- Note:\n  <!--\n\n## Target\n\nStep zero.\n\n-->", "  <!-- a note -->"):
            with self.subTest(first):
                shared = f"# Runbooks\n\n{first}\n\nStep one.\n\n## Target\n\nStep two.\n\n## Other\n\nRead it.\n"
                self.assertFalse(rd.sectioned(shared))
                unresolved(shared, "README.md#target", "target", form)
        # A code span is one the scan pairs on one line (`rd.unspanned`). The page pairs a backtick with one on a
        # later line of its paragraph, and opens a span behind a backslash that another backslash escapes. So
        # where a line keeps a backtick outside the spans of its line, the page can show a tag with an `id` that
        # the scan reads as code between two backticks, on that line or on a later one of its run of lines, and
        # can show as code the anchor that leads such a line, which the scan counts.
        for first in ('See `foo\nbar` <i id="target">x</i> `baz`',
                      'See `foo\nbar\nbaz` <i id="target">x</i> `qux` and `quux',
                      'See \\\\`a` <i id="target">x</i> `b`', 'See \\``a` <i id="target">x</i> `b`',
                      'See `foo\n<a id="target"></a> bar` baz',
                      # A backtick inside markup the page has begun to read opens no span there: a link's
                      # destination, its title, the label of a reference link, the tag of the anchor that
                      # leads the line, and a web address.
                      'See [a](x`y) <i id="target">x</i> [b](z`w)', 'See [a](x "t`") <i id="target">x</i> `z',
                      'See [a][x`y] <i id="target">x</i> [b][x`y]\n\n[x`y]: other.md',
                      '<a id="a`b"></a> <i id="target">x</i> `c"></a>',
                      'See https://a.example/`b <i id="target">x</i> `c',
                      # The page reads a link's destination and its title on the line after the one that opens
                      # the link too.
                      'See [a](\nx`y) <i id="target">x</i> [b](z`w)', 'See [a](x\n"t`") <i id="target">x</i> `z'):
            with self.subTest(first):
                shared = f"# Runbooks\n\n{first}\n\nStep one.\n\n## Target\n\nStep two.\n\n## Other\n\nRead it.\n"
                self.assertFalse(rd.sectioned(shared))
                unresolved(shared, "README.md#target", "target", form)
        # A heading of letters, digits, spaces and plain punctuation forms the page's anchor, also a second time.
        body = self.body + b"Edit it as [the README](README.md#target) states.\n"
        (self.root / RUNBOOK).write_bytes(body)
        for first in ("## Step 2: read (again), please?", "## Target", "## Target ##", "##  Target: ", "## C# and F#",
                      "Some text.\n\n---"):
            with self.subTest(first):
                shared = f"# Runbooks\n\n{first}\n\nStep one.\n\n## Target\n\nStep two.\n\n## Other\n\nRead it.\n"
                readme.write_text(shared)
                self.assertTrue(rd.sectioned(shared))
                readme.write_text(shared.replace("Read it.", "Read it. Again."))
                unlinked = rd.entry_digest(RUNBOOK, self.root)
                readme.write_text(shared)
                self.assertEqual(rd.entry_digest(RUNBOOK, self.root), unlinked)
        # Outside the form the scan's own anchors are not the page's either: a heading the scan counts inside a
        # raw HTML block is text on the page, and a link to it resolves no more than any other.
        unresolved("# Runbooks\n\n## One\n\n<pre>\n### Ghost\n</pre>\n", "README.md#ghost", "ghost", form)
        # In the form, a link to an anchor the README does not hold reads STALE and has no digest: beside a link
        # to the whole README, and spelled with an escape, which cites the whole README and the anchor it names.
        shared = "# Runbooks\n\n## One\n\nStep one.\n"
        for link in ("README.md#no-such-anchor) and [it](README.md", "README.md#no%2Dsuch%2Danchor",
                     "README.md#no&#45;such-anchor", "README.md#no\\-such-anchor", "README.md?plain=1#no-such-anchor",
                     "./README.md?a=b&c=d#no-such-anchor"):
            with self.subTest(link):
                unresolved(shared, link, "no-such-anchor", "the README no longer holds", "the README does not hold")
        # A fragment written after the name README.md in any other place is looked up too: in a reference
        # definition whose destination stands on the line after its label, and in a sentence.
        for text in ("Edit it as [the README][edit] states.\n\n[edit]:\n  {}\n", "See {} for the rules.\n",
                     "Edit it as [the README][edit] states.\n\n[edit]:\n  <{}> 'The rules'\n"):
            with self.subTest(text):
                unresolved(shared, "README.md#no-such-anchor", "no-such-anchor", "the README no longer holds",
                           "the README does not hold", text)
        # A fragment the scan may read short, as one with a parenthesis, never resolves: only an anchor of letters,
        # digits, `-` and `_` does, whatever explicit anchor the README holds.
        shared = '# Runbooks\n\n<a id="no(such"></a>\n## One\n\n<a id="a.b"></a>\nStep one.\n'
        self.assertTrue(rd.sectioned(shared))
        for link, anchor in (("README.md#no(such)anchor", "no(such"), ("README.md#a.b", "a.b"),
                             ("README.md#no%28such", "no(such")):
            with self.subTest(link):
                unresolved(shared, link, anchor, "the README no longer holds", "the README does not hold")
        # Outside an inline link the fragment runs to the next space, so one that goes on behind a parenthesis, a
        # bracket or a quote is looked up whole and resolves to no anchor the README holds for its first part.
        shared = "# Runbooks\n\n## Does\n\nStep one.\n"
        self.assertIn("does", rd.section_spans(shared)[0])
        for link in ("README.md#does(foo)exist", "README.md#does[x", 'README.md#does"x', "README.md?a(b)#does(x"):
            for text in ("Edit it as [the README][edit] states.\n\n[edit]:\n  {}\n", "See {} for the rules.\n"):
                with self.subTest(link=link, text=text):
                    unresolved(shared, link, link.partition("#")[2], "the README no longer holds",
                               "the README does not hold", text)
        # Each form of destination ends its fragment where the page does. A bare one runs to a blank or to the
        # parenthesis that closes its inline link, so `>` is a character of it; one in angle brackets runs to
        # `>`, so a parenthesis and a blank are characters of it; and a backslash keeps the parenthesis or the
        # `>` behind it in the fragment. The fragment is looked up whole, in an inline link, in a definition and
        # in a mention the scan reads as no link (a destination behind a blank, a definition's destination on
        # the line below).
        inline, spaced = "Edit it as [the README]({}) states.\n", "Edit it as [the README]( {} ) states.\n"
        defined = "Edit it as [the README][edit] states.\n\n[edit]: {}\n"
        below = "Edit it as [the README][edit] states.\n\n[edit]:\n  {}\n"
        for link, anchor, texts in (("README.md#does>x", "does>x", (inline, defined, spaced, below)),
                                    ("<README.md#does)x>", "does)x", (inline, defined, below)),
                                    ("<README.md#does x>", "does x", (inline, defined, below)),
                                    ("README.md#does\\)x", "does)x", (inline, defined, spaced, below)),
                                    ("<README.md#does\\>x>", "does>x", (inline, defined, below))):
            for text in texts:
                with self.subTest(link=link, text=text):
                    unresolved(shared, link, anchor, "the README no longer holds", "the README does not hold", text)
        # The same forms around the anchor alone resolve to its section, so each closer still ends a fragment. A
        # mention the scan reads as no link cites the whole README beside the anchor, and so does a destination
        # in angle brackets that no `>` closes on its line, which is no link on the page.
        section, whole = b"## Does\n\nStep one.\n", shared.encode()
        for link, text, cited in (("README.md#does", inline, section), ("README.md#does", defined, section),
                                  ("README.md#does", spaced, whole), ("README.md#does", below, whole),
                                  ("<README.md#does>", inline, section), ("<README.md#does>", defined, section),
                                  ("<README.md#does>", below, whole),
                                  ("<README.md#does> 'The rules'", defined, section),
                                  ("<README.md#does> 'The rules'", below, whole),
                                  ("README.md#does 'The rules'", inline, section),
                                  ("README.md#does 'The rules'", defined, section),
                                  ("<README.md#does\n>", inline, whole)):
            with self.subTest(link=link, text=text):
                body = self.body + text.format(link).encode()
                (self.root / RUNBOOK).write_bytes(body)
                readme.write_text(shared)
                verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, cited)})
                self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"})
                self.assertEqual(rd.entry_digest(RUNBOOK, self.root), rested(body, cited))
        # The committed README stays in that form, so each committed runbook is bound to the sections it links.
        committed = (ROOT / rd.RUNBOOKS / "README.md").read_text(encoding="utf-8")
        section = rd.cited_sections({"editing-the-directory-file"}, committed)[0][0]
        self.assertTrue(section.startswith(b"## Editing the directory file\n"))
        self.assertLess(len(section), len(committed.encode()))

    def test_the_digest_command_prints_the_digest_check_accepts_for_a_runbook(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        readme.write_text('# Runbooks\n\n<a id="edit-file"></a>\n### Editing the directory file\n\nStep one.\n\n'
                          "### Reading a store record\n\nRead it.\n")

        def digest(path):
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.object(rd, "ROOT", self.root), redirect_stdout(out), redirect_stderr(err):
                status = rd.main(["digest", path])
            return status, out.getvalue(), err.getvalue()

        for link in (b"", b"Edit it as [the README](README.md#edit-file) states.\n",
                     b"Edit it as [the README](README.md#edit-file) states, and read as\n"
                     b"[the README](README.md#reading-a-store-record) states.\n",
                     b"See [the README](README.md).\n"):
            with self.subTest(link):
                body = self.body + link
                (self.root / RUNBOOK).write_bytes(body)
                status, printed, _ = digest(RUNBOOK)
                self.assertEqual((status, len(printed), printed[-1:]), (0, 65, "\n"))
                recorded = entry(**{**rehearsed(body), "verified_sha256": printed.strip()})
                self.assertEqual(self.check(recorded)["runbooks"], {SLUG: "VERIFIED"})
        self.assertEqual(digest(RUNBOOK)[1].strip(), rested(body, readme.read_bytes()))
        (self.root / RUNBOOK).write_bytes(self.body)
        self.assertEqual(digest(RUNBOOK)[1].strip(), sha(self.body))
        # A runbook that links an anchor the README lacks has no digest to record, and neither has a path outside
        # the runbook directory or one that names no file.
        (self.root / RUNBOOK).write_bytes(self.body + b"See [the README](README.md#no-such-section).\n")
        status, printed, refusal = digest(RUNBOOK)
        self.assertEqual((status, printed), (2, ""))
        self.assertIn("links docs/runbooks/failover/README.md sections ['no-such-section'], which the README does not "
                      "hold", refusal)
        for path in ("docs/x.md", "docs/runbooks/failover/absent.md", "docs/runbooks/failover/../failover/other.md"):
            self.assertEqual(digest(path)[:2], (2, ""), path)

    def test_the_digest_command_reads_every_committed_runbook(self):
        for path in sorted({e["file"] for e in json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]}):
            out = io.StringIO()
            with redirect_stdout(out):
                self.assertEqual(rd.main(["digest", path]), 0, path)
            self.assertRegex(out.getvalue(), r"\A[0-9a-f]{64}\n\Z")

    def test_bytes_moved_between_a_runbook_and_a_readme_section_it_links_read_its_entry_stale(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        lead, anchor = "# Runbooks\n\n", '<a id="edit-file"></a>\n### Editing the directory file\n\nStep one.\n'
        body = self.body + b"Edit it as [the README](README.md#edit-file) states.\n"

        def status(data, section, recorded):
            (self.root / RUNBOOK).write_bytes(data)
            readme.write_text(lead + section)
            return self.check(entry(**{**rehearsed(data), "verified_sha256": recorded}))["runbooks"][SLUG]

        # The rehearsal ran the runbook with a trailing space and the section as the README holds it.
        recorded = rd.rested_digest(body + b" ", [anchor.encode()])
        self.assertEqual(status(body + b" ", anchor, recorded), "VERIFIED")
        # The space leaves the runbook's end and leads the section's first line, where the anchor still counts:
        # both files changed, and the bytes of the runbook followed by the section's are the same as before.
        self.assertEqual(rd.cited_sections({"edit-file"}, lead + " " + anchor)[0], [(" " + anchor).encode()])
        self.assertEqual(status(body, " " + anchor, recorded), "STALE")
        # A runbook that links no README section records the SHA-256 of its own bytes, and one that links some
        # the SHA-256 of each part's digest in turn.
        self.assertEqual(rd.rested_digest(self.body, []), sha(self.body))
        self.assertEqual(recorded, rested(body + b" ", anchor.encode()))

    def test_a_source_a_readme_section_cites_is_anchored_in_the_sections_list_and_bound_by_a_linking_entry(self):
        readme, dynamo = self.root / rd.RUNBOOKS / "README.md", "crates/kestrike/src/storage/store/dynamo.rs"
        text = ("# Runbooks\n\nThe check is `scripts/hit-gate.py`.\n\n## Reading a store record\n\n"
                "The key is built in `storage/store/dynamo.rs`, `fn text`.\n\n## Parameters\n\nNone.\n")
        readme.write_text(text)
        self.assertTrue(rd.sectioned(text))
        top = {"anchor": "runbooks", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def read_open"}]}
        store = {"anchor": "reading-a-store-record", "sources": [{"path": dynamo, "symbol": "pub fn text"}]}
        both = {"anchor": "", "sources": [*top["sources"], *store["sources"]]}
        # The list anchors each production source the README cites, under a section that holds the citing line:
        # the section's own heading, one above it, or the whole README.
        for sections in ([top, store], [{**both, "anchor": "runbooks"}], [both]):
            with self.subTest(sections):
                self.assertEqual(self.check(entry(), sections=sections)["runbooks"], {SLUG: "DRAFT"})
        cites = f"{rd.README} cites the production sources "
        self.refuse(cites + f"['{dynamo} (line 7)', 'scripts/hit-gate.py (line 3)'], which the sections list", entry())
        self.refuse(cites + f"['{dynamo} (line 7)'], which the sections list", entry(), sections=[top])
        self.refuse(cites + "['scripts/hit-gate.py (line 3)'], which the sections list", sections=[store])
        # A listed source is one its section cites, by a declaration that resolves as production code, and a
        # listed section is one the README holds, once.
        for message, sections in (
                (f"the sections list anchors {dynamo} for section 'parameters' of {rd.README}, which cites no such "
                 "source", [top, {**store, "anchor": "parameters"}]),
                (f"{rd.README} section 'reading-a-store-record' is STALE: its source anchor {dynamo} 'pub fn gone' "
                 "does not resolve as production code", [top, {**store, "sources": [{"path": dynamo,
                                                                                    "symbol": "pub fn gone"}]}]),
                (f"the sections list names sections ['gone'], which {rd.README} does not hold",
                 [top, {**store, "anchor": "gone"}]),
                (f"a section of {rd.README} repeats in the sections list", [top, store, store]),
                ("the sections are no list of", [top, {"anchor": "parameters"}]),
                ("the sections are no list of", [top, {"anchor": "parameters", "sources": []}]),
                ("the sections are no list of", [top, {**store, "extra": 1}]),
                ("the sections are no list of", [top, {**store, "sources": [{"path": dynamo}]}])):
            with self.subTest(message):
                self.refuse(message, entry(), sections=sections)
        # In a README with no heading and no anchor, a section named in the list is one the README lacks.
        readme.write_text("The check is `scripts/hit-gate.py`.\n")
        self.refuse(f"the sections list names sections ['ghost'], which {rd.README} does not hold", entry(),
                    sections=[{**top, "anchor": "ghost"}])
        self.assertEqual(self.check(entry(), sections=[{**top, "anchor": ""}])["runbooks"], {SLUG: "DRAFT"})
        readme.write_text(text)
        # A line of the README that names a source file keeps to plain text, as a runbook's does.
        readme.write_text(text.replace("`scripts/hit-gate.py`", "scripts/<b>hit</b>-gate.py"))
        self.refuse(f"{rd.README} names a source file on a line this check does not read in full (line 3)",
                    entry(), sections=[store])
        readme.write_text(text)
        # A link of the README to a source file names a file git tracks, as a runbook's does.
        for link, missing in (("../../../scripts/hit-gates.py", "scripts/hit-gates.py"),
                              ("../../../scripts/hit-gates.py#L10:20", "scripts/hit-gates.py"),
                              ("hit-gate.py", rd.RUNBOOKS + "hit-gate.py")):
            with self.subTest(link):
                readme.write_text(text + f"\nSee [the reader]({link}).\n")
                self.refuse(f"{rd.README} links the source files ['{missing}'], which git does not track",
                            entry(), sections=[top, store])
        readme.write_text(text + "\nWrite a link as `[the reader](../../../scripts/hit-gates.py)`.\n")
        self.assertEqual(self.check(entry(), sections=[top, store])["runbooks"], {SLUG: "DRAFT"})
        readme.write_text(text)

        def digest(body, sections, *sources, edit=b"", readme=text):
            """The digest over `body`, the anchors `sections` of the text `readme` and the `sources`, each a path
            with the section anchor and the symbol of each declaration the sections list anchors in it for a
            cited line the entry links, as the files stand followed by the bytes `edit`."""
            parts = rd.cited_sections(set(sections), readme)[0]
            return sha(bytes.fromhex(rested(body, *parts)) + b"".join(
                bytes(1).join(part.encode() for part in (path, *bound)) + bytes(1)
                + hashlib.sha256((ROOT / path).read_bytes() + edit).digest() for path, *bound in sources))

        def linking(fragment):
            body = self.body + b"Read it as [the README](README.md%s) states.\n" % fragment
            (self.root / RUNBOOK).write_bytes(body)
            return body

        # A rehearsed entry records, inside its digest, the file of each source that a section it links cites:
        # the `digest` command prints that digest from the committed index, and `check` compares it.
        (self.root / rd.RUNBOOKS / "index.json").write_bytes(indexed([], [top, store]))
        body = linking(b"#reading-a-store-record")
        recorded = digest(body, ["reading-a-store-record"], (dynamo, "reading-a-store-record", "pub fn text"))
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), recorded)
        self.assertNotEqual(recorded, rested(body, *rd.cited_sections({"reading-a-store-record"}, text)[0]))
        verified = entry(**{**rehearsed(body), "verified_sha256": recorded})
        self.assertEqual(self.check(verified, sections=[top, store])["runbooks"], {SLUG: "VERIFIED"})
        # The source changed after the rehearsal: the entry recorded another file than the one that stands.
        earlier = digest(body, ["reading-a-store-record"], (dynamo, "reading-a-store-record", "pub fn text"),
                         edit=b"\n")
        result = self.check({**verified, "verified_sha256": earlier}, sections=[top, store])
        self.assertEqual(result["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: {RUNBOOK} or the {rd.README} sections it links "
                      f"['reading-a-store-record'] or a source those sections cite ['{dynamo}'] changed after its "
                      "verified_sha256 was recorded", result["open"]["runbooks"])
        # The declaration the list anchors is part of what the entry recorded: the list naming another
        # declaration of the unchanged file reads the entry STALE.
        moved = {**store, "sources": [{"path": dynamo, "symbol": "pub fn classify"}]}
        self.assertEqual(self.check(verified, sections=[top, moved])["runbooks"], {SLUG: "STALE"})
        both_symbols = {**store, "sources": [*store["sources"], *moved["sources"]]}
        self.assertEqual(self.check(verified, sections=[top, both_symbols])["runbooks"], {SLUG: "STALE"})
        self.assertEqual(self.check({**verified, "verified_sha256": digest(
            body, ["reading-a-store-record"], (dynamo, "reading-a-store-record", "pub fn classify",
                                               "reading-a-store-record", "pub fn text"))},
            sections=[top, both_symbols])["runbooks"], {SLUG: "VERIFIED"})
        # A section that cites no source binds none, and a link to the whole README binds every source it cites.
        body = linking(b"#parameters")
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), rested(body, b"## Parameters\n\nNone.\n"))
        body = linking(b"")
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), digest(
            body, [""], (dynamo, "reading-a-store-record", "pub fn text"),
            ("scripts/hit-gate.py", "runbooks", "def read_open")))
        # Two sections that cite one file anchor a declaration each, and an entry records the declaration of the
        # section it links: the list with the two declarations exchanged, which anchors the same declarations of
        # the unchanged file, reads the entry STALE. A section above the linked one that anchors the file is
        # recorded with it.
        twice = ("# Runbooks\n\n## First\n\nThe check is `scripts/hit-gate.py`.\n\n## Second\n\n"
                 "The reader is `scripts/hit-gate.py` too.\n")
        first = {"anchor": "first", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def read_open"}]}
        second = {"anchor": "second", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def read_file"}]}
        swapped = [{**first, "sources": second["sources"]}, {**second, "sources": first["sources"]}]
        readme.write_text(twice)
        (self.root / rd.RUNBOOKS / "index.json").write_bytes(indexed([], [first, second]))
        body = linking(b"#first")
        recorded = digest(body, ["first"], ("scripts/hit-gate.py", "first", "def read_open"), readme=twice)
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), recorded)
        verified = entry(**{**rehearsed(body), "verified_sha256": recorded})
        self.assertEqual(self.check(verified, sections=[first, second])["runbooks"], {SLUG: "VERIFIED"})
        self.assertEqual(self.check(verified, sections=swapped)["runbooks"], {SLUG: "STALE"})
        above = {"anchor": "runbooks", "sources": [{"path": "scripts/hit-gate.py", "symbol": "def parse"}]}
        self.assertEqual(self.check(verified, sections=[above, first, second])["runbooks"], {SLUG: "STALE"})
        self.assertEqual(self.check({**verified, "verified_sha256": digest(
            body, ["first"], ("scripts/hit-gate.py", "first", "def read_open", "runbooks", "def parse"),
            readme=twice)}, sections=[above, first, second])["runbooks"], {SLUG: "VERIFIED"})
        readme.write_text(text)
        body = linking(b"")
        # The digest is read from an index `check` admits.
        (self.root / rd.RUNBOOKS / "index.json").write_bytes(indexed([], [top]))
        with self.assertRaises(rd.Refusal) as caught:
            rd.entry_digest(RUNBOOK, self.root)
        self.assertIn(cites + f"['{dynamo} (line 7)']", str(caught.exception))
        # An index that is no regular file at its path is refused as `check` refuses it, whatever the README
        # cites: a link to an index `check` would admit, a link to nothing and a directory are no empty index.
        # Only an index that nothing stands at reads as empty, and then the README's citations lack their anchors.
        index, unlinked = self.root / rd.RUNBOOKS / "index.json", "# Runbooks\n\n## Parameters\n\nNone.\n"
        (self.root / "elsewhere.json").write_bytes(indexed([], [top, store]))

        def planted(plant):
            """Put what `plant` makes in place of whatever stands at the index's path."""
            if index.is_symlink() or index.is_file():
                index.unlink()
            elif index.is_dir():
                index.rmdir()
            plant()

        for label, plant in (("a link to an index", lambda: index.symlink_to(self.root / "elsewhere.json")),
                             ("a link to nothing", lambda: index.symlink_to(self.root / "gone.json")),
                             ("a directory", index.mkdir)):
            for cited in (text, unlinked):
                with self.subTest(label, cited=cited):
                    planted(plant)
                    readme.write_text(cited)
                    with self.assertRaises(rd.Refusal) as caught:
                        rd.entry_digest(RUNBOOK, self.root)
                    self.assertIn(f"optional pinned file {rd.RUNBOOKS}index.json is no regular file in its own "
                                  "spelling", str(caught.exception))
        planted(lambda: None)
        readme.write_text(unlinked)
        self.assertEqual(rd.entry_digest(RUNBOOK, self.root), rested(body, unlinked.encode()))
        readme.write_text(text)
        with self.assertRaises(rd.Refusal) as caught:
            rd.entry_digest(RUNBOOK, self.root)
        self.assertIn(cites + f"['{dynamo} (line 7)', 'scripts/hit-gate.py (line 3)']", str(caught.exception))

    def test_an_explicit_anchor_behind_a_marker_labels_the_heading_below_it(self):
        # An anchor directly above a heading names that heading's section, at the head of its line or behind a
        # list or quote marker, so an edit under the heading stales an entry that links the anchor.
        anchor = '<a id="foo"></a>'
        for lead in (anchor, f"- {anchor}", f"> {anchor}", f"1. {anchor}", f"   {anchor}", f"> - {anchor}"):
            with self.subTest(lead):
                shared = f"# Runbooks\n\n{lead}\n## Instructions\n\nStep one.\n\n## Other\n\nRead it.\n"
                self.assertTrue(rd.sectioned(shared))
                self.assertEqual(rd.section_spans(shared)[0]["foo"], (2, 7))
                self.assertEqual(rd.cited_sections({"foo"}, shared)[0],
                                 [f"{lead}\n## Instructions\n\nStep one.\n\n".encode()])
        # An anchor with text behind it on its line labels no heading: its section ends before the next one.
        shared = f"# Runbooks\n\n- {anchor} step\n## Instructions\n\nStep one.\n"
        self.assertEqual(rd.section_spans(shared)[0]["foo"], (2, 3))

    def test_a_readme_link_in_any_spelling_cites_what_its_destination_names(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        shared = ("# Runbooks\n\n## Shared observations\n\n### Editing the directory file\n\nStep one.\n\n"
                  "### Reading a store record\n\nRead it.\n\n## Parameters\n\nNone.\n")
        section, named = b"### Editing the directory file\n\nStep one.\n\n", "README.md#editing-the-directory-file"

        def statuses(link, cited, edit):
            """The entry's status with the README as `shared` and after `edit` replaces text of it, for a runbook
            holding `link` whose digest covers its bytes and the README bytes `cited`."""
            body = self.body + f"Edit it as {link} states.\n".encode()
            (self.root / RUNBOOK).write_bytes(body)
            verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, cited)})
            readme.write_text(shared)
            before = self.check(verified)["runbooks"][SLUG]
            readme.write_text(shared.replace(*edit))
            return before, self.check(verified)["runbooks"][SLUG]

        for link in (f"[the README]({named})", f"[the README](./{named})", f'[the README]({named} "The edit rules")',
                     f"[the README](<{named}>)", f"[the README][edit]\n\n[edit]: {named}\n\nIt",
                     f"[the README]({named}) and again [the README]({named})"):
            with self.subTest(link):
                self.assertEqual(statuses(link, section, ("Step one.", "Step one, then step two.")),
                                 ("VERIFIED", "STALE"))
                self.assertEqual(statuses(link, section, ("Read it.", "Read it twice.")), ("VERIFIED", "VERIFIED"))
        # A link naming README.md cites the whole file by default. A recognized section link cites only that section.
        for link in ("[the README](../failover/README.md#editing-the-directory-file)", "[the README](README.md)",
                     "[the README](https://example.com/tree/README.md#editing-the-directory-file)"):
            with self.subTest(link):
                self.assertEqual(statuses(link, shared.encode(), ("Read it.", "Read it twice.")), ("VERIFIED", "STALE"))
        # The scan reads a link by its shape. Link-shaped text that the page shows as code, or that closes no
        # link text, cites what its destination names, which binds more than the page links.
        for link in (f"this example:\n\n```\n[the README]({named})\n```\n\nIt", f"the token ]({named}), which"):
            with self.subTest(link):
                self.assertEqual(statuses(link, section, ("Step one.", "Step one, then step two.")),
                                 ("VERIFIED", "STALE"))
                self.assertEqual(statuses(link, section, ("Read it.", "Read it twice.")), ("VERIFIED", "VERIFIED"))
        # A mention of README.md that is the destination of no recognized link cites the whole file too: a reference
        # definition whose destination stands on the next line, and a recognized link beside such a mention.
        for link in (f"[the README][edit]\n\n[edit]:\n  {named}\n\nIt",
                     "[the README](READ&#77;E.md#editing-the-directory-file)",
                     "[the README](README\\.md#editing-the-directory-file)",
                     "[the README](READ%4DE.md#editing-the-directory-file)",
                     "[the README](READ&#x4d;E&period;md#editing-the-directory-file)",
                     "[the README](README.md#editing%2Dthe%2Ddirectory%2Dfile)",
                     "[the README](README.md#editing&#45;the-directory-file)",
                     "[the README](README.md#editing\\-the-directory-file)",
                     f"[the README][edit]\n\n[edit]:\n  <{named}>\n  'The edit rules'\n\nIt",
                     f"[the README]({named}) and [its rules][edit]\n\n[edit]:\n  {named}\n\nIt",
                     f"```\n[the README]({named})\n```\n\n[Its rules][edit]\n\n[edit]:\n  {named}\n\nIt"):
            with self.subTest(link):
                self.assertEqual(statuses(link, shared.encode(), ("Step one.", "Step one, then step two.")),
                                 ("VERIFIED", "STALE"))
                self.assertEqual(statuses(link, shared.encode(), ("Read it.", "Read it twice.")), ("VERIFIED", "STALE"))

    def test_an_explicit_readme_anchor_above_a_heading_cites_the_section_of_that_heading(self):
        readme = self.root / rd.RUNBOOKS / "README.md"
        note = '<a id="note"></a> A note on reads.\n\nIts text.\n\n'
        for gap in ("", "\n", '\n<a id="older-name"></a>\n\n'):
            with self.subTest(gap):
                labeled = (f'<a id="edit-file"></a>\n{gap}### Editing the directory file\n\nStep one.\n\n'
                           f"#### A detail\n\nMore.\n\n{note}")
                shared = f"# Runbooks\n\n{labeled}### Reading a store record\n\nRead it.\n"
                for anchor, section, edit, other in (("edit-file", labeled, "More.", "Read it."),
                                                     ("note", note, "Its text.", "Step one.")):
                    readme.write_text(shared)
                    body = self.body + f"Edit it as [the README](README.md#{anchor}) states.\n".encode()
                    (self.root / RUNBOOK).write_bytes(body)
                    verified = entry(**{**rehearsed(body), "verified_sha256": rested(body, section.encode())})
                    self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"}, anchor)
                    readme.write_text(shared.replace(other, other + " Again."))
                    self.assertEqual(self.check(verified)["runbooks"], {SLUG: "VERIFIED"}, anchor)
                    readme.write_text(shared.replace(edit, edit + " Again."))
                    self.assertEqual(self.check(verified)["runbooks"], {SLUG: "STALE"}, anchor)

    def test_an_action_source_changed_after_its_digest_reads_stale(self):
        slug = SLUG
        moved = {**rehearsed(self.body), "actions": [{**ACTION, "sha256": "0" * 64}]}
        report = self.check(entry(**moved))
        self.assertEqual(report["runbooks"], {slug: "STALE"})
        self.assertEqual(report["open"]["runbooks"][0], f"runbook {slug} is STALE: its action source "
                         "scripts/readiness.py changed after its sha256 was recorded")
        limited = {**moved, "status": "VERIFIED WITH LIMITATIONS", "limitations": ["no release"]}
        (self.root / RUNBOOK).write_bytes(self.body + b"An edited step.\n")
        self.assertEqual(self.check(entry(**limited))["open"]["runbooks"], [
            f"runbook {slug} is STALE: {RUNBOOK} changed after its verified_sha256 was recorded; runbook {slug} is "
            "STALE: its action source scripts/readiness.py changed after its sha256 was recorded",
            "the alarm catalog is absent, so no runbook slug is checked", STANDING])
        (self.root / RUNBOOK).write_bytes(self.body)
        self.assertEqual(self.check(entry(**rehearsed(self.body)))["runbooks"], {slug: "VERIFIED"})
        unbound = {**rehearsed(self.body), "actions": [{**ACTION, "sha256": None}]}
        self.refuse(f"runbook {slug} is verified without the sha256 of its action source scripts/readiness.py",
                    entry(**unbound))
        self.refuse("sha256 is neither null nor a SHA-256", entry(actions=[{**ANCHOR, "sha256": "x"}]))

    def test_an_action_source_decodes_as_its_language_reads_it(self):
        self.assertTrue(rd.source_text("a.rs", b"fn a() {}\n"))
        self.assertFalse(rd.source_text("a.rs", b"fn a() {}\n// \xff\n"))
        self.assertFalse(rd.source_text("a.py", b"def a():\n    pass\n# \xff\n"))
        self.assertTrue(rd.source_text("a.py", b"# -*- coding: latin-1 -*-\ndef a():\n    pass\n# \xff\n"))
        self.assertFalse(rd.source_text("a.py", b"# -*- coding: no-such-codec -*-\n"))
        with mock.patch.object(rd, "source_text", return_value=False):
            self.refuse(f"runbook {SLUG} is STALE: its action source scripts/readiness.py does not "
                        "decode as its language reads it", entry())

    def test_a_runbook_or_optional_file_over_the_input_limit_is_refused_before_its_read(self):
        with mock.patch.object(rd, "INPUT_LIMIT", len(self.body)):
            self.assertIn(SLUG, self.check(entry(actions=[]))["runbooks"])
        record, ctx = self.pair(entry())
        stat = Path.stat

        def empty(path, *args, **kwargs):
            """`path`'s status with a size of zero, as a path check reads a file that grows before it is opened."""
            info = stat(path, *args, **kwargs)
            return os.stat_result((*info[:6], 0, *info[7:10]))

        # The limit is judged on the open file: a size the path reported earlier admits no read.
        with mock.patch.object(rd, "INPUT_LIMIT", len(self.body) - 1), mock.patch.object(Path, "stat", empty), \
                mock.patch.object(gate.os, "fdopen", side_effect=AssertionError("the file was read")):
            self.refused(record, f"runbook {SLUG} {self.root / RUNBOOK!r} exceeds {len(self.body) - 1} bytes", ctx)
        with mock.patch.object(rd, "INPUT_LIMIT", 10), \
                mock.patch.object(rd, "PINS", {"runbooks_sha256": rd.PINS["runbooks_sha256"]}), \
                mock.patch.object(gate.os, "fdopen", side_effect=AssertionError("the file was read")), \
                self.assertRaises(rd.Refusal) as caught:
            rd.pinned_files()
        self.assertIn("docs/runbooks/failover/index.json", str(caught.exception))
        self.assertIn("exceeds 10 bytes", str(caught.exception))
        fstat = os.fstat

        def shrunk(descriptor):
            """The open file's status with one byte fewer, as the size reads before the file grows during its read."""
            info = fstat(descriptor)
            return os.stat_result((*info[:6], info.st_size - 1, *info[7:10]))

        with mock.patch.object(gate.os, "fstat", shrunk):
            self.refused(record, f"runbook {SLUG} {self.root / RUNBOOK!r} grew while it was read", ctx)
        with self.assertRaises(rd.Refusal) as caught:
            gate.read_file(self.root / "docs/runbooks/failover/absent.md", "runbook absent", rd.INPUT_LIMIT)
        self.assertIn("is unreadable", str(caught.exception))

    def test_an_optional_pinned_file_reads_absent_only_when_no_entry_stands_at_its_path(self):
        path = rd.PINS["alarms_sha256"][0]
        pins = {"alarms_sha256": rd.PINS["alarms_sha256"]}
        with mock.patch.object(rd, "ROOT", self.root), mock.patch.object(rd, "PINS", pins):
            self.assertEqual(rd.pinned_files(), {"alarms_sha256": None})
            catalog = self.root / path
            catalog.parent.mkdir(parents=True)
            catalog.write_bytes(b'{"rows": []}')
            self.assertEqual(rd.pinned_files(), {"alarms_sha256": b'{"rows": []}'})
            catalog.unlink()
            # A link whose target is gone is a malformed entry, not an absent catalog: it is refused, so the
            # cross-checks that a present catalog runs are never skipped on it.
            catalog.symlink_to(self.root / "gone.json")
            with self.assertRaises(rd.Refusal) as caught:
                rd.pinned_files()
            self.assertIn(path, str(caught.exception))
            catalog.unlink()
            # A link in a parent component refuses the read as well, whether its target is gone or present.
            parent, moved = catalog.parent, self.root / "moved"
            parent.rename(moved)
            parent.symlink_to(self.root / "gone")
            with self.assertRaises(rd.Refusal):
                rd.pinned_files()
            parent.unlink()
            (moved / catalog.name).write_bytes(b'{"rows": []}')
            parent.symlink_to(moved)
            with self.assertRaises(rd.Refusal):
                rd.pinned_files()

    def test_a_runbook_whose_directory_becomes_a_link_as_it_is_opened_is_refused(self):
        record, ctx = self.pair(entry())
        self.assertEqual(rd.check(record, ctx)["runbooks"], {SLUG: "DRAFT"})
        folder = self.root / RUNBOOK
        folder = folder.parent
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir()
        (elsewhere / Path(RUNBOOK).name).write_bytes(b"# Another file's bytes\n")
        real_open, swapped = os.open, []

        def swapping(path, *args, **kwargs):
            """Open `path`, first putting a link to another directory in place of the runbook directory, as a writer
            who swaps a path component while the check opens the runbook does. The swap precedes the first open
            that names the directory or the runbook."""
            if not swapped and Path(os.fsdecode(path)).name in (folder.name, Path(RUNBOOK).name):
                swapped.append(path)
                folder.rename(self.root / "original")
                folder.symlink_to(elsewhere)
            return real_open(path, *args, **kwargs)

        with mock.patch.object(os, "open", swapping):
            self.refused(record, f"runbook {SLUG} names {RUNBOOK}, which is no file under {rd.RUNBOOKS} in its own "
                         "spelling", ctx)
        self.assertTrue(swapped)

    def test_a_runbook_directory_that_is_a_link_at_every_read_but_the_path_resolution_is_refused(self):
        record, ctx = self.pair(entry())
        folder, original, elsewhere = (self.root / RUNBOOK).parent, self.root / "original", self.root / "elsewhere"
        elsewhere.mkdir()
        (elsewhere / Path(RUNBOOK).name).write_bytes(b"# Another file's bytes\n")
        real_open, real_stat, real_resolve, linked = os.open, os.stat, Path.resolve, []

        def link(put):
            """Put a link to `elsewhere` in place of the runbook directory, or put the directory back."""
            if put and not os.path.islink(folder):
                os.rename(folder, original)
                os.symlink(elsewhere, folder)
                linked.append(put)
            elif not put and os.path.islink(folder):
                os.unlink(folder)
                os.rename(original, folder)

        def named(path):
            return not isinstance(path, int) and Path(os.fsdecode(path)).name in (folder.name, Path(RUNBOOK).name)

        def opening(path, *args, **kwargs):
            link(named(path))
            return real_open(path, *args, **kwargs)

        def reading_status(path, *args, **kwargs):
            link(named(path))
            return real_stat(path, *args, **kwargs)

        def resolving(path, *args, **kwargs):
            link(False)
            return real_resolve(path, *args, **kwargs)

        # Path resolution sees the original directory. The patched `open` and `stat` calls see the same outside
        # file, so their metadata can agree even when the resolved path is inside the repository.
        with mock.patch.object(os, "open", opening), mock.patch.object(os, "stat", reading_status), \
                mock.patch.object(Path, "resolve", resolving):
            self.refused(record, f"runbook {SLUG} names {RUNBOOK}, which is no file under {rd.RUNBOOKS} in its own "
                         "spelling", ctx)
        self.assertTrue(linked)

    def test_an_action_source_over_the_input_limit_is_refused_before_its_read(self):
        source = ROOT / ANCHOR["path"]
        size, fdopen = source.stat().st_size, os.fdopen
        record, ctx = self.pair(entry())

        def unread(descriptor, *args, **kwargs):
            self.assertFalse(os.path.samestat(os.fstat(descriptor), source.stat()), "the action source was read")
            return fdopen(descriptor, *args, **kwargs)

        with mock.patch.object(rd, "INPUT_LIMIT", size):
            self.assertEqual(rd.check(record, ctx)["runbooks"], {SLUG: "DRAFT"})
        with mock.patch.object(rd, "INPUT_LIMIT", size - 1), mock.patch.object(gate.os, "fdopen", unread):
            self.refused(record, f"runbook {SLUG} action source {source!r} exceeds {size - 1} bytes", ctx)

    def test_an_action_names_its_source_by_its_repository_relative_path(self):
        # Another spelling of the same file resolves on one checkout and names nothing on the next.
        for spelling in (str(ROOT / ANCHOR["path"]), "./" + ANCHOR["path"], "scripts/../" + ANCHOR["path"]):
            self.refuse(f"runbook {SLUG} action {spelling} is not its source's repository-relative path",
                        entry(actions=[{**ANCHOR, "path": spelling, "sha256": None}]))

    def test_the_anchor_and_the_digest_judge_the_one_read_of_the_action_source(self):
        source = ROOT / ANCHOR["path"]
        renamed = source.read_bytes().replace(b"\ndef check(", b"\ndef checked(")
        read_open, reads = gate.read_open, []

        def rewritten(versions):
            """`gate.read_open`, returning for the action source the next of `versions` on each read and the file's
            own bytes once they run out, as a file rewritten while the check reads it. Every read of a file passes
            through `gate.read_open`, a read by path included, so `reads` counts each read of the source once."""
            def reader(descriptor, path, *args):
                data = read_open(descriptor, path, *args)
                if Path(path) != source:
                    return data
                reads.append(path)
                return versions[len(reads) - 1] if len(reads) <= len(versions) else data
            return reader

        # The check resolves the anchor against the bytes it hashes. The first read lacks the anchor's symbol and
        # the file on disk declares it, so resolving the anchor from a second read would succeed.
        with mock.patch.object(gate, "read_open", rewritten([renamed])):
            self.refuse(f"runbook {SLUG} is STALE: its action anchor {ANCHOR['path']} {ANCHOR['symbol']!r} does not "
                        "resolve as production code", entry())
        self.assertEqual(len(reads), 1)
        # The entry records the on-disk digest. A STALE result distinguishes hashing the modified read from
        # rereading the file.
        del reads[:]
        with mock.patch.object(gate, "read_open", rewritten([source.read_bytes() + b"# A later line.\n"])):
            report = self.check(entry(**rehearsed(self.body)))
        self.assertEqual(report["runbooks"], {SLUG: "STALE"})
        self.assertIn(f"runbook {SLUG} is STALE: its action source {ANCHOR['path']} changed after its sha256 was "
                      "recorded", "; ".join(report["open"]["runbooks"]))
        self.assertEqual(len(reads), 1)
        self.assertEqual(self.check(entry())["runbooks"], {SLUG: "DRAFT"})
        # Two anchors in one source judge one read of it. A second read here would lack the second anchor's
        # symbol, as a file rewritten between the two anchors does.
        del reads[:]
        second = {**ANCHOR, "symbol": "def judge", "sha256": None}
        later = source.read_bytes().replace(b"\ndef judge(", b"\ndef judged(")
        self.assertNotEqual(later, source.read_bytes())
        with mock.patch.object(gate, "read_open", rewritten([source.read_bytes(), later])):
            report = self.check(entry(actions=[{**ANCHOR, "sha256": None}, second]))
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT"})
        self.assertEqual(len(reads), 1)

    def test_an_action_source_the_first_look_missed_is_never_read_for_its_anchor(self):
        # The path names nothing when the check first looks and a source declaring the symbol when the anchor is
        # resolved. The check opened no source, so the anchor is judged in the empty bytes the digest covers, and an
        # entry recording the digest of no bytes stays refused.
        repository_path, looks = mf.repository_path, []

        def appearing(path):
            looks.append(path)
            return (f"path {path} does not resolve", None) if len(looks) == 1 else repository_path(path)

        empty = {**ANCHOR, "sha256": sha(b"")}
        with mock.patch.object(mf, "repository_path", appearing):
            self.refuse(f"runbook {SLUG} is STALE: its action anchor {ANCHOR['path']} {ANCHOR['symbol']!r} does not "
                        "resolve as production code", entry(**{**rehearsed(self.body), "actions": [empty]}))
        self.assertGreater(len(looks), 1)
        # The path names test code when the check opens it and a production file when the anchor is resolved, as a
        # link put in its place afterwards would. The anchor is judged at the place of the file the check opened.
        test_code = TEST_ANCHOR
        del looks[:]

        def moved(path):
            looks.append(path)
            return repository_path(path if len(looks) == 1 else ANCHOR["path"])

        with mock.patch.object(mf, "repository_path", moved):
            self.refuse(f"runbook {SLUG} is STALE: its action anchor {test_code['path']} {test_code['symbol']!r} does "
                        f"not resolve as production code: producer {test_code['path']} is test code",
                        entry(actions=[test_code]))
        # A directory at the path is no source to open, whatever stands there when the anchor is resolved.
        self.refuse(f"runbook {SLUG} action source scripts is no file in its own spelling",
                    entry(actions=[{"path": "scripts", "symbol": "def check", "sha256": None}]))

    def test_a_draft_entry_holds_no_action_digest(self):
        for digest in (ACTION["sha256"], "0" * 64):
            self.refuse(f"runbook {SLUG} is DRAFT with the sha256 of its action source {ANCHOR['path']}",
                        entry(actions=[{**ANCHOR, "sha256": digest}]))
        self.refuse(f"runbook {SLUG} is verified without the sha256 of its action source {ANCHOR['path']}",
                    entry(**{**rehearsed(self.body), "actions": [{**ANCHOR, "sha256": None}]}))

    def test_a_limited_entry_keeps_the_runbooks_gate_open_with_its_limitations(self):
        slug = SLUG
        limited = {**rehearsed(self.body), "status": "VERIFIED WITH LIMITATIONS",
                   "limitations": ["the release path is unrehearsed"]}
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        record, ctx = self.pair(entry(alarms=["hold-device"], **limited),
                                alarms=alarm_catalog(("hold-device", "page", slug)), record=lifted)
        self.refused(record, f"gate runbooks is lifted while runbook {slug} reads VERIFIED WITH LIMITATIONS, so it "
                     "holds the gate until a later rehearsal lets it read VERIFIED: the release path is unrehearsed",
                     ctx)
        unlifted = self.check(entry(alarms=["hold-device"], **limited),
                              alarms=alarm_catalog(("hold-device", "page", slug)))
        self.assertEqual(unlifted["runbooks"], {slug: "VERIFIED WITH LIMITATIONS"})

    def test_a_paging_runbook_verified_at_the_tabletop_alone_holds_the_runbooks_gate(self):
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        tabletop = entry(alarms=["hold-device"], **rehearsed(self.body))
        live = entry(alarms=["hold-device"], **{**rehearsed(self.body), "rungs": ["tabletop", "isolated-live"]})
        why = (f"runbook {SLUG} reads VERIFIED without the isolated-live or game-day rung, which paging alarm "
               "hold-device asks of it before the first writable wave")
        paging = alarm_catalog(("hold-device", "page", SLUG))
        self.assertIn(why, self.check(tabletop, alarms=paging)["open"]["runbooks"])
        self.refuse(f"gate runbooks is lifted while {why}", tabletop, alarms=paging, record=lifted)
        self.assertNotIn("runbooks", self.check(live, alarms=paging, record=lifted)["open"])
        game_day = {**rehearsed(self.body), "rungs": ["tabletop", "game-day"]}
        self.assertNotIn("runbooks", self.check(entry(alarms=["hold-device"], **game_day), alarms=paging,
                                                record=lifted)["open"])
        # A runbook that only ticket rows link keeps the non-author tabletop as its minimum rung.
        ticket = alarm_catalog(("hold-device", "ticket", SLUG))
        self.assertNotIn("runbooks", self.check(tabletop, alarms=ticket, record=lifted)["open"])
        # A DRAFT entry keeps the gate open regardless of its rungs.
        draft = self.check(entry(alarms=["hold-device"]), alarms=paging)["open"]["runbooks"]
        self.assertIn(f"runbook {SLUG} is DRAFT", draft)
        self.assertFalse([reason for reason in draft if "without the isolated-live or game-day rung" in reason])

    def test_a_runbook_with_an_irreversible_or_high_blast_radius_step_needs_a_live_rung(self):
        for effect in ("IRREVERSIBLE, TWO-PERSON-REQUIRED", "REVERSIBLE, HIGH-BLAST-RADIUS"):
            with self.subTest(effect):
                body = self.body + f"\n| Highest effect and overlays | {effect} |\n".encode()
                (self.root / RUNBOOK).write_bytes(body)
                report = self.check(entry(**rehearsed(body)), alarms=alarm_catalog())
                self.assertIn(f"runbook {SLUG} reads VERIFIED without the isolated-live or game-day rung, which its "
                              "IRREVERSIBLE or HIGH-BLAST-RADIUS step asks of it before the first writable wave",
                              report["open"]["runbooks"])
                live = {**rehearsed(body), "rungs": ["tabletop", "isolated-live"]}
                self.assertFalse([why for why in self.check(entry(**live), alarms=alarm_catalog())["open"]["runbooks"]
                                  if "rung" in why])
        body = self.body + b"\n| Highest effect and overlays | REVERSIBLE |\n"
        (self.root / RUNBOOK).write_bytes(body)
        report = self.check(entry(**rehearsed(body)), alarms=alarm_catalog())
        self.assertFalse([why for why in report["open"]["runbooks"] if "rung" in why])

    def test_a_mild_effect_is_read_from_the_header_table_alone_and_a_risky_one_on_any_line(self):
        title, rest = b"# Hold on one impaired volume\n\n", b'\n<a id="rb-hold-device"></a>\n\n## RB hold store\n'
        lead = f"runbook {SLUG} reads VERIFIED without the isolated-live or game-day rung, which "
        risky = lead + "its IRREVERSIBLE or HIGH-BLAST-RADIUS step asks of it before the first writable wave"
        unstated = lead + ("its header, stating no READ-ONLY or REVERSIBLE effect in the row `Highest effect and "
                           "overlays` of the table under its title, asks of it before the first writable wave")
        mild, row = b"| Highest effect and overlays | REVERSIBLE |\n", b"| Highest effect and overlays | IRREVERSIBLE |"
        others = [name for name in rd.HEADER_ROWS if name != rd.EFFECT]

        def rung_reasons(body, **changes):
            (self.root / RUNBOOK).write_bytes(body)
            reasons = self.check(entry(**{**rehearsed(body), **changes}), alarms=alarm_catalog())["open"]["runbooks"]
            return [why for why in reasons if "rung" in why]

        def valued(value):
            return header(b"| Highest effect and overlays | " + value + b" |\n")

        # The header table stands under the title with the README's rows, and its effect row states one of the two
        # mild classes in plain text.
        for value in (b"REVERSIBLE", b"READ-ONLY", b"REVERSIBLE, TWO-PERSON-REQUIRED (step 3)",
                      b"REVERSIBLE (a restart of the service); step F2 REVERSIBLE, TWO-PERSON-REQUIRED (a key change)"):
            for ending in (b"\n", b"\r\n"):
                with self.subTest(value=value, ending=ending):
                    self.assertEqual(rung_reasons((title + valued(value) + rest).replace(b"\n", ending)), [])
        # An IRREVERSIBLE effect or a HIGH-BLAST-RADIUS overlay on any line that names the row needs a live rung:
        # in the header table or outside it, shown or hidden, in any spelling of the row, the name or the class,
        # beside a mild header too.
        for rows in (row + b"\n", row.replace(b"overlays |", b"overlays  |") + b"\n",
                     b"|Highest effect and overlays|IRREVERSIBLE|\n", row + b"\r\n", b"  " + row + b"  \n",
                     b"| Highest effect and overlays | REVERSIBLE, HIGH-BLAST-RADIUS |\n",
                     b"Highest effect and overlays | IRREVERSIBLE\n",
                     b"| Highest  effect and overlays | IRREVERSIBLE |\n",
                     b"| highest effect and overlays | IRREVERSIBLE |\n",
                     b"| Highest effect and overlays | REVERSIBLE, then irreversible |\n",
                     b"| Highest effect and overlays | REVERSIBLE; HIGH BLAST RADIUS |\n",
                     b"- **Effect:** IRREVERSIBLE, TWO-PERSON-REQUIRED (the release)\n",
                     b"- **Effect:** REVERSIBLE, HIGH-BLAST-RADIUS\n", b"- **Effect:** I&#82;REVERSIBLE\n",
                     b"- **Effect:** IRREV**ERS**IBLE\n", b"- **Effect:** HIGH\\-BLAST\\-RADIUS\n",
                     b"- **Effect:** IRRE[VERS](https://example.com)IBLE\n",
                     b"- **Effect:** HIGH-[BLAST](https://example.com)-RADIUS\n",
                     b"- **Effect:** IRRE[VERS]IBLE\n", b"- **Effect:** IRRE[**VERS**](https://example.com)IBLE\n",
                     b"- **Effect:** IRRE[VERS][]IBLE\n",
                     b"- **Effect:** IRRE[](https://example.com/" + b"a" * 320 + b")VERSIBLE\n",
                     b"- **Effect:** IRRE[](a)[](b)[](c)[](d)[](e)[](f)VERS**`~_[]_~`**IBLE\n",
                     b"Step 4 of RB-retirement is IRREVERSIBLE.\n"):
            with self.subTest(rows):
                for body in (title + header(rows) + rest, title + header(mild + rows) + rest,
                             title + header() + rest + b"\n" + rows,
                             title + header() + rest + b"\n```\n" + rows + b"```\n",
                             title + header() + rest + b"\n<!--\n" + rows + b"-->\n"):
                    self.assertEqual(rung_reasons(body), [risky])
                    self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        # A paragraph runs on behind a quote marker and behind a closed anchor that leads its line, so the page
        # shows the words of the class side by side, and a mild header over them is held by the step.
        for text in (b"> Step 1: Effect is HIGH\n> BLAST RADIUS.\n",
                     b'Step 1: Effect is HIGH\n<a id="step-1"></a>BLAST RADIUS.\n',
                     b'> Step 1: Effect is HIGH\n> <a id="step-1"></a>BLAST\n>RADIUS.\n',
                     # The markers of a nested quote, and those of a quote inside a list item behind its blanks.
                     b"> > Step 1: Effect is HIGH\n> > BLAST\n>> RADIUS.\n",
                     b"- > Step 1: Effect is HIGH\n  > BLAST\n\t>RADIUS.\n"):
            with self.subTest(text):
                body = title + header() + rest + b"\n" + text
                self.assertEqual(rung_reasons(body), [risky])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        # The page reads the anchor and the line end as written and the escape and the character reference
        # beside them decoded: an anchor whose `id` holds a percent escape, a backslash or a tab ahead of it
        # shows nothing, and a lone carriage return ends a line. So the words join over both where a backslash
        # or a character reference stands in the name behind them.
        for text in (b'Step 1: Effect is HIGH\n<a id="step%221"></a>BLAST\\-RADIUS.\n',
                     b'Step 1: Effect is HIGH\n<a\tid="step-1"></a>BLAST\\-RADIUS.\n',
                     b'Step 1: Effect is HIGH\n<a id="\\\\"></a>BLAST\\-RADIUS.\n',
                     b'Step 1: Effect is HIGH\n<a id="step%221"></a>&#66;LAST RADIUS.\n'):
            with self.subTest(text):
                body = title + header() + rest + b"\n" + text
                self.assertEqual(rung_reasons(body), [risky])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        for ending in (b"\r", b"\r\n"):
            with self.subTest(ending=ending):
                body = (title + header() + rest + b"\n> Step 1: Effect is HIGH\n> BLAST\\-RADIUS.\n").replace(
                    b"\n", ending)
                self.assertEqual(rung_reasons(body), [risky])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        # A file whose header table states no mild effect in that form reads as the riskiest: a file with no row;
        # a row outside the table under the title; a row the page hides, shows as code or quotes; a table that is
        # not the README's; a value that is no plain mild class; a row whose name the page shows as the effect's.
        bare = title + header(b"") + rest
        hidden = (b"```\n" + mild + b"```\n", b"~~~~ text\n" + mild + b"~~~~\n", b"<!--\n" + mild + b"-->\n",
                  b"<!-- " + mild.rstrip() + b" -->\n", b"Some text <!--\n" + mild + b"-->\n", b"    " + mild,
                  b"\t" + mild, b"The header row reads `" + mild.rstrip() + b"`.\n", mild,
                  b"Highest effect and overlays: REVERSIBLE\n", b"[x]: other.md \"\n" + mild + b"\"\n",
                  b"| Row | Content |\n| --- | --- |\n" + mild)
        table = b"| Row | Content |\n| --- | --- |\n"
        for body in (bare, title + rest, *(bare + b"\n" + text for text in hidden),
                     title + mild + rest, title + table + mild + rest,
                     title + header().replace(b"| --- | --- |\n", b"") + rest,
                     title + header().replace(table, b"| Row |\n| --- |\n") + rest,
                     title + header().replace(table, b"| Row | Content | Note |\n| --- | --- | --- |\n") + rest,
                     title + header().replace(table, b"|Row|Content|\n|---|---|\n") + rest,
                     title + b"Some text.\n\n" + header() + rest, b"\n" + title + header() + rest,
                     title.rstrip(b"\n") + b"\n" + header() + rest, b"## Hold\n\n" + header() + rest,
                     b"# Hold <details>\n\n" + header() + rest,
                     title + b"Some text <!--\n" + header() + b"-->\n" + rest,
                     title + header().replace(b"| Owner | x |\n", b"| Owner | x |\n\n") + rest,
                     title + header().replace(b"| Owner | x |\n", b"| Owner | </td></tr></table><details> |\n") + rest,
                     title + header().replace(b"| Owner | x |\n", b"") + rest,
                     title + header(names=[*others, "Note"]) + rest,
                     title + header(names=[others[1], others[0], *others[2:]]) + rest,
                     title + valued(b"<!-- REVERSIBLE -->") + rest, title + valued(b"`REVERSIBLE`") + rest,
                     title + valued(b"REVERSIBLE | a third cell") + rest, title + valued(b"NONE") + rest,
                     title + valued(b"REVERSIBLEX") + rest, title + valued(b"REVERSIBLE [1](#note)") + rest,
                     title + header(b"|Highest effect and overlays|REVERSIBLE|\n") + rest,
                     title + header(b"| Highest effect and overlays  | READ-ONLY |\n") + rest,
                     title + header(b"| Highest  effect and overlays | READ-ONLY |\n") + rest,
                     title + header(b"| highest effect and overlays | READ-ONLY |\n") + rest,
                     title + header(mild + b"| Highest effect and overlays  | everything it touches |\n") + rest,
                     title + header(mild + b"| Highest  effect and overlays | everything it touches |\n") + rest,
                     title + header(mild + b"| Highest effect and overlay&#115; | everything |\n") + rest,
                     title + header(mild + b"Highest effect and overlay&#115; | everything\n") + rest,
                     title + header(mild + mild) + rest,
                     title + header(mild + b"| Highest effect and overlays | &#74;RREVERSIBLE |\n") + rest):
            with self.subTest(body):
                self.assertEqual(rung_reasons(body), [unstated])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "isolated-live"]), [])
        for value in (b"REVERSIBLE, HIGH\\-BLAST\\-RADIUS", b"REVERSIBLE, &#73;RREVERSIBLE"):
            with self.subTest(value):
                self.assertEqual(rung_reasons(title + valued(value) + rest), [risky])
        # A mild effect also asks that the page show the file's text as the scan reads it: outside code spans and
        # fenced blocks, no tag but an anchor that leads its line, and no link but `[text](destination)` with a
        # destination free of spaces, quotes, parentheses, angle brackets and backslashes; and on every line,
        # inside a code span or a fenced block too, no comment opener and no run of three backticks or tildes
        # off the first column. Under other markup the page can show a class that the text spells another way.
        marked = lead + ("its text, holding what this check does not read in full (an HTML tag outside a code "
                         "span, a comment opener anywhere, a run of three backticks or tildes off the first column "
                         "of a line, a link other than `[text](destination)` with a plain destination, a `<` or "
                         "such a link on a line that keeps a backtick outside its code spans or opens one inside "
                         "a link, a tag, a web address or a footnote's label, or after such a line, up to the next "
                         "blank line or fenced block, or a character outside ASCII), asks of it before the first "
                         "writable wave")
        for text in (b"- **Effect:** IRRE[](https://x/foo(and(bar)))VERSIBLE\n", b"Read <b>this</b> first.\n",
                     b'- **Effect:** IRRE[VERS](https://example.com "a title")IBLE\n',
                     b"- **Effect:** IRRE[VERS](https://example.com/a_(b))IBLE\n",
                     b"- **Effect:** IRRE[VERS](<https://example.com/a b>)IBLE\n",
                     b"- **Effect:** IRRE[VERS](a\\)b)IBLE\n", b"- **Effect:** IRRE[VERS][note]IBLE\n",
                     b"- **Effect:** IRRE[VERS][" + b"a" * 320 + b"]IBLE\n",
                     b"- **Effect:** IRRE<b\n>VERS</b>IBLE\n", b"- **Effect:** IRRE<!-- a > b\nc -->VERSIBLE\n",
                     b'- **Effect:** IRRE<span title=">">VERS</span>IBLE\n',
                     b"- **Effect:** IRRE<span title='a>b' lang=\"<en>\">VERS</span>IBLE\n",
                     b'- **Effect:** HIGH<wbr title="a\n>">-BLAST-RADIUS\n',
                     b"- **Effect:** IRRE![](mark.png)VERSIBLE\n", b"- **Effect:** IRRE[](a%29b)VERSIBLE\n",
                     b"- **Effect:** I&#82;RE[](a&rpar;b)VERSIBLE\n",
                     "- **Effect:** IRREVERS\u0406BLE\n".encode(), "- **Effect:** IRRE\u034fVERSIBLE\n".encode(),
                     b"- **Effect:** IRREVERS&#1030;BLE\n", b"- **Effect:** &#8238;ELBISREVERRI\n",
                     "Wait \u2014 then go.\n".encode(), b"Wait &mdash; then go.\n",
                     b"Read this <!-- or that --> first.\n", b"<!-- a note -->\n", b"<!--\na note\n-->\n",
                     b"IRRE<script>x</script>VERSIBLE\n", b"<details>\nMore.\n</details>\n", b"x < y\n",
                     b"See <https://example.com>.\n", b"- ```\n  ls\n  ```\n", b"   ```\nls\n   ```\n",
                     b"See [the note][note].\n\n[note]: other.md\n", b"See [the note][].\n", b"![a mark](mark.png)\n",
                     b'See [the note](other.md "The note").\n', b"See [the note](<other file.md>).\n",
                     b"See [the note](other\\).md).\n", b"See [the note](other(1).md).\n",
                     b"See [the note](\nother.md).\n",
                     b"Run `ls\n<b>` now.\n", b"Run \\`<b>\\` now.\n", b'<a id="x" class="y"></a>\n',
                     b'Read <a id="x"></a> this.\n', b"~~~\n<!--\n~~~\n",
                     # An anchor behind a code span that leads its line leads no line: the page shows the span
                     # as code and the word behind the anchor beside it.
                     b'`IRRE`<a id="x"></a>VERSIBLE\n',
                     b"Then [the site](https://example.com/a?b=c&d=e) opens.\n",
                     b"Then [the site](https://example.com/a%20b) opens.\n",
                     # An angle bracket is no character of a plain destination.
                     b"See [the note](a>b.md).\n", b"See [the note](a<b.md).\n",
                     # A comment opener is held inside a code span, as inside the fenced block above, and a run
                     # of three backticks or tildes off the first column inside either and in a sentence.
                     b"Write `<!--` first.\n", b"Run ```ls``` now.\n", b"Strike ~~~this~~~ out.\n",
                     b"~~~\nprintf '```'\n~~~\n",
                     # A code span is one the scan pairs on one line. The page pairs a backtick with one on a
                     # later line of its paragraph, and opens a span behind a backslash that another backslash
                     # escapes, so it can show as a tag what the scan reads as code between two backticks of a
                     # line: here the tag that splits a class name. A line that keeps a backtick outside the
                     # spans of its line is held with every `<` on it, a `<` ahead of that backtick too, and so
                     # is each line after it in its run of lines: a span that wraps over one line end, one that
                     # wraps over two and leaves the last line's backticks in pairs, and a span behind an
                     # escaped backslash or an escaped backtick. A line that holds a form feed alone is no
                     # blank line on the page and ends no run.
                     b"See `foo\nbar` I<span></span>RREVERSIBLE `baz`\n",
                     b"See `foo\nbar\nbaz` I<span></span>RREVERSIBLE `qux` and `quux\n",
                     b"See \\\\`a` I<span></span>RREVERSIBLE `b`\n", b"See \\``a` I<span></span>RREVERSIBLE `b`\n",
                     b"See `foo\n\x0c\nbar `<dir>` baz\n", b"Run `ls <dir>` now and `ls\n-l` then.\n",
                     # The page takes a backtick into the markup it has begun to read, and pairs the others
                     # without it: a link's destination, with a title behind it too, the tag of the anchor
                     # that leads a line, and a web address, which runs to the next blank. The scan pairs
                     # that backtick with the next one and reads as code the tag between them.
                     b"See [a](x`y) I<span></span>RREVERSIBLE [b](z`w).\n",
                     b'See [a](x`y "t") I<span></span>RREVERSIBLE `z).\n',
                     b'<a id="a`b"></a> I<span></span>RREVERSIBLE `c"></a>\n',
                     b"See https://a.example/`b I<span></span>RREVERSIBLE https://a.example/`c.\n",
                     b"See www.a.example/`b I<span></span>RREVERSIBLE `c.\n",
                     # The page reads the label of a footnote's definition ahead of the line's text, a
                     # backtick in it too, and shows the text behind the label with the footnotes.
                     b"See [^a`b].\n\n[^a`b]: `c` I<span></span>RREVERSIBLE `d\n"):
            with self.subTest(text):
                body = title + header() + rest + b"\n" + text
                self.assertEqual(rung_reasons(body), [marked])
                self.assertEqual(rung_reasons(body, rungs=["tabletop", "game-day"]), [])
        for text in (b"Run `ls <dir>` and ``a ` <b>`` now.\n", b"```sh\nls <dir> > out\n<b>\n```\n",
                     b"~~~\n[a][b] ![c](d)\n~~~\n", b'<a id="more"></a>\n### More\n', b'-  <a name="more"></a> More.\n',
                     b"See [the note](other.md#part) and [RB-x](./RB-x.md).\n",
                     b"Then [the site](https://example.com/a/b?c=d#e) and a &amp; b &lt; c.\n",
                     b"- [ ] A box, a note[^1] and a ] bracket [here].\n", b"Wait! Then go.\n",
                     # A quote marker joins words and no two letters of one.
                     b"IRRE>VERSIBLE and HIGH-BLA>ST-RADIUS name no class.\n",
                     # A `>` inside a line is text the page shows, alone or as the head of an arrow.
                     b"HIGH > BLAST RADIUS and high -> blast > radius name no class.\n",
                     # A line the scan pairs no span on is held for a `<` or a link of another form alone, and
                     # a run of such lines ends at a blank line, of spaces and tabs too, and at a fenced block,
                     # where the page's paragraph has ended.
                     b"Run `ls\n-l` now, then [the note](other.md).\n", b"See `foo\nbar\n\nRun `ls <dir>` now.\n",
                     b"See `foo\nbar\n \t\nRun `ls <dir>` now.\n", b"See `foo\n```\nls\n```\nRun `ls <dir>` now.\n",
                     # A span opens behind a link its line has closed and behind an address a blank has
                     # ended, and a span that holds the opening of a link is code on the page too.
                     b"See [the note](other.md) and run `ls <dir>` now.\n",
                     b"See https://example.com/a and run `ls <dir>` now.\n",
                     b"Write `[a](b` and `c) <dir>` so.\n",
                     # A span stands between the texts on its two sides, so a bracket that closes ahead of it
                     # and one that opens behind it form no link of another form.
                     b"Read [the note]`<dir>`[again] now.\n",
                     # A span opens behind a footnote's label that its bracket has closed.
                     b"A note[^1] and run `ls <dir>` now.\n",
                     # The scan models no table: the page ends a cell at a pipe inside a span, so the tag of
                     # this row is live there, and the scan reads the span whole.
                     b"| a | b |\n| --- | --- |\n| x ` y | <b>z</b> | v ` w |\n"):
            with self.subTest(text):
                self.assertEqual(rung_reasons(title + header() + rest + b"\n" + text), [])
        # Each character begins at most one form of markup, so a long run of it after the letters of a class name
        # has one reading, and the scan ends where the run ends.
        for run, effect in (("[]" * 2000, "marked"), ("<!--><x-->" * 2000, "marked"), ("](a)" * 2000, "mild"),
                            ("*" * 4000, "mild"), ("<!--" * 2000, "marked")):
            with self.subTest(run[:12]):
                self.assertEqual(rd.stated_effect((title + header() + rest).decode() + f"hi{run}x and i{run}x\n"),
                                 effect)
        # Between two words a line's quote markers and a closed anchor begin no other form either, and a `>`
        # inside a line ends the scan.
        for run, effect in (("> " * 4000, "mild"), ('<a id="a"></a>' * 2000, "marked"), ("<a " * 2000, "marked"),
                            ("\n> " * 4000, "mild"), ("\n" + " >" * 4000, "mild"), ("\n" + " " * 8000, "mild")):
            with self.subTest(run[:12]):
                self.assertEqual(rd.stated_effect((title + header() + rest).decode() + f"high{run}x\n"), effect)
        lifted = edited(lambda r: r["gates"]["runbooks"].update(lifted=True))
        (self.root / RUNBOOK).write_bytes(bare)
        ticket = alarm_catalog(("hold-device", "ticket", SLUG))
        self.refuse(f"gate runbooks is lifted while {unstated}", entry(alarms=["hold-device"], **rehearsed(bare)),
                    alarms=ticket, record=lifted)

    def test_the_header_rows_the_check_reads_are_the_rows_of_the_readmes_header_contract(self):
        readme = committed(f"{rd.RUNBOOKS}README.md")
        table = readme[readme.index("| Row | Content |"):].split("\n\n")[0].splitlines()
        self.assertEqual(tuple(table[:2]), rd.HEADER)
        self.assertEqual(tuple(line.split("|")[1].strip() for line in table[2:]), rd.HEADER_ROWS)

    def test_every_committed_runbook_states_its_effect_in_the_header_table_under_its_title(self):
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        stated = {e["file"]: rd.stated_effect(committed(e["file"])) for e in entries}
        self.assertEqual({path for path, effect in stated.items() if effect is None}, set())
        counts = {effect: sorted(stated.values()).count(effect) for effect in ("mild", "risky")}
        self.assertEqual(counts, {"mild": 12, "risky": 17})

    def test_a_procedure_a_paging_row_reaches_through_its_guide_needs_a_live_rung(self):
        guide, name, alarm = "docs/runbooks/failover/RB-route-device.md", Path(RUNBOOK).name, "volume-impaired"
        head = "# Device\n\n| Alarm | Severity | Means | Read first | Procedure |\n| --- | --- | --- | --- | --- |\n"
        line = f"| `{alarm}` | page | x | y | [{SLUG}]({name}#rb-hold-device) |\n"
        guide_entry = entry("RB-route-device", file=guide, kind="investigation", alarms=[alarm])
        paging = alarm_catalog((alarm, "page", "RB-route-device"))
        tabletop = entry(**rehearsed(self.body))
        live = entry(**{**rehearsed(self.body), "rungs": ["tabletop", "game-day"]})
        other = entry("RB-other", file="docs/runbooks/failover/other.md", **rehearsed(self.body))

        def through(text, procedure=tabletop, alarms=paging):
            """The ids the check holds to a live rung through the guide whose text is `text`, with the fixture
            procedure as `procedure` and RB-other, in another file, verified at the tabletop alone."""
            (self.root / guide).write_bytes(text.encode())
            reasons = self.check(guide_entry, other, procedure, alarms=alarms)["open"]["runbooks"]
            lead = f"reads VERIFIED without the isolated-live or game-day rung, which paging alarm {alarm} asks "
            return sorted(why.split()[1] for why in reasons if lead + "of it through RB-route-device before" in why)

        self.assertEqual(through(head + line), [SLUG])
        self.assertEqual(through(head + line, live), [])
        # In a guide in plain text, the line that names the alarm holds the procedure's file in a plain link or
        # bare, in a row of any shape, and each name may be split by emphasis marks or a plain link.
        for cell in (f"[{SLUG}](./{name}#rb-hold-device)", f"[RB-third](missing.md), then [{SLUG}](./{name})", name,
                     "**hold**-device.md", "[hold](notes.md)-device.md"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [SLUG])
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n", live), [])
        # The file's name counts as a whole name: behind a directory, before an anchor or a sentence's end, and
        # inside no longer name.
        for cell in (f"see {rd.RUNBOOKS}{name}.", f"../failover/{name}#rb-hold-device", f"({name}), then"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [SLUG])
        self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | Open {name}... |\n"), [SLUG])
        # The closed anchor that may lead a line shows nothing, so a file's name or an alarm's id in its `id` is
        # none on the page.
        self.assertEqual(through(f'{head}<a id="{name}"></a> `{alarm}` pages.\n'), [])
        self.assertEqual(through(f'{head}<a id="{alarm}"></a> Open {name}.\n'), [])
        self.assertEqual(through(f'{head}<a id="x"></a> `{alarm}`: open {name}.\n'), [SLUG])
        # An id the line-by-line scan cannot find, as one that holds a line end, reaches every procedure.
        for odd in ("volume\nimpaired", "volume\rimpaired", "volume impaired", "volume.impaired"):
            with self.subTest(odd):
                broken = alarm_catalog((odd, "page", "RB-route-device"))
                (self.root / guide).write_bytes((head + line).encode())
                reasons = self.check(entry("RB-route-device", file=guide, kind="investigation", alarms=[odd]), other,
                                     tabletop, alarms=broken)["open"]["runbooks"]
                self.assertEqual(sorted(why.split()[1] for why in reasons if "through RB-route-device before" in why),
                                 [SLUG, "RB-other"])
        for cell in (f"old-{name}", f"old.{name}", f"{name}.bak", f"x{name}", f"{name}x", f"{name}..bak",
                     f"{name}.-bak", f"{name}/x",
                     f"[the copy](old-{name}.bak)"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [])
        for row in (f"|`{alarm}`|page|x|y|[{SLUG}]({name})|\n", f"   {line}", f"1. Rows:\n\n    {line}",
                    f"`{alarm}` | page | x | y | [{SLUG}]({name})\n",
                    f"| `{alarm}` | page | x | y | [{SLUG}]({name}) | a sixth cell |\n",
                    f"| `{alarm}` | page | a \\| b | y | [{SLUG}]({name}) |\n",
                    f"| volume&#45;impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| volume\\-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| _{alarm}_ | page | x | y | [{SLUG}]({name}) |\n",
                    f"| __{alarm}__ | page | x | y | [{SLUG}]({name}) |\n",
                    f"| volume-**impaired** | page | x | y | [{SLUG}]({name}) |\n",
                    f"| `volume`-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| [volume](https://example.com)-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| [volume](notes.md)-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| [volume](https://example.com/{'a' * 320})-impaired | page | x | y | [{SLUG}]({name}) |\n",
                    f"| `{alarm}` | ticket | x | y | [{SLUG}]({name}) |\n"):
            with self.subTest(row):
                self.assertEqual(through(head + row), [SLUG])
        # No fenced block at the first column hides a line from the scan, whatever fences stand around or above it.
        for text in (f"# Device\n\n```\n{line}```\n", f"# Device\n\n````md\n```\n````\n\n{head[10:]}{line}",
                     f"# Device\n\n~~~md\n```\n~~~\n\n{head[10:]}{line}"):
            with self.subTest(text):
                self.assertEqual(through(text), [SLUG])
        # A line that names the alarm and holds a bracket outside a plain inline link can reach a procedure the
        # line does not spell out, so every procedure the guide names anywhere is held for the alarm.
        for text in (f"{head}| `{alarm}` | page | x | y | [repair] |\n\n[repair]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [repair] |\n\n[repair]: hold&#45;device.md\n",
                     f"{head}| `{alarm}` | page | x | y | [re`pair](x.md) `] |\n\n[re`pair](x.md) `]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [Open [the] procedure]({name}) |\n",
                     f"{head}| `{alarm}` | page | x | y | [Open] the procedure |\n\nElsewhere: [{SLUG}]({name}).\n"):
            with self.subTest(text):
                self.assertEqual(through(text), [SLUG])
        # A guide outside plain text reaches every procedure of the index for every paging alarm it answers: under
        # a tag, a comment, an image, a reference link, a link with a title, an angle destination or an escape, an
        # indented fence or a character outside ASCII, the page can show an id or a file name that no reading of
        # the text holds, on the alarm's line or on another.
        for cell in (f"[{SLUG}](<{name}#rb-hold-device>)", f'[{SLUG}]({name}#rb-hold-device "The hold")',
                     f"[{SLUG}]({name} 'The hold')", f"[{SLUG}](<./{name}>)", f"[{SLUG}](hold&#45;device.md)",
                     f"[{SLUG}](hold%2Ddevice.md)", f"[{SLUG}](hold\\-device.md)", f'<a href="{name}">{SLUG}</a>',
                     f"<https://example.com/tree/{rd.RUNBOOKS}{name}>", 'hold-<span title=">">device.md',
                     "hold-<!-- -->device.md", '<a href="hold-&#9;device.md">open</a>', "hold-<b\n>device.md"):
            with self.subTest(cell):
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n"), [SLUG, "RB-other"])
                self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | {cell} |\n", live), ["RB-other"])
        for text in (f"{head}| volume<!-- -->-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| volume<wbr>-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| volume&shy;-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| volume&#8203;-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f'{head}| volume-[impaired](notes.md "a (short) note") | page | x | y | [{SLUG}]({name}) |\n',
                     f"{head}| volume-[**impaired**](a\\)b) | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume][note]-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume][]-[impaired] | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume][{'a' * 320}]-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| [volume](https://example.com/a(b(c)))-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f'{head}| volume-[impaired](notes.md "a) note") | page | x | y | [{SLUG}]({name}) |\n',
                     f"{head}| volume![](mark.png)-impaired | page | x | y | [{SLUG}]({name}) |\n",
                     f'<table>\n<tr><td>{alarm}</td><td><a href="{name}">open</a></td></tr>\n</table>\n',
                     f'<table>\n<tr><td>{alarm}</td><td>page</td>\n<td><a href="{name}">open</a></td></tr>\n</table>\n',
                     f"# Device\n\n<!--\n{line}-->\n", f"# Device\n\n- ```\n  {line}  ```\n",
                     f"# Device\n\n```{alarm}``` is the id the pager shows.\n\n{head[10:]}{line}",
                     f"{head}| `{alarm}` | page | x | y | [Open the procedure][repair] |\n\n[repair]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [Open the procedure][repair] |\n\n[repair]:\n  {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [Check](missing.md), then [Open][repair] |\n\n"
                     f"[repair]: <./{name}> 'The hold'\n",
                     f"{head}| `{alarm}` | page | x | y | [repair](<x) |\n\n[repair]: {name}\n",
                     f"{head}| `{alarm}` | page | x | y | [repair](x\\) |\n\n[repair]: {name}\n",
                     f'{head}| `{alarm}` | page | x | y | [repair](x "t\\") |\n\n[repair]: {name}\n',
                     f"The alarm `{alarm}` opens [the procedure](\n{name}).\n",
                     f"{head}{line}\nSee the caf\u00e9 note.\n", f"{head}{line}\nSee <b>this</b> first.\n",
                     # A tag the scan reads as code between two backticks of a line is live on the page where
                     # a span wraps onto that line, or onto an earlier line of its run of lines.
                     f"{head}{line}\nSee `foo\nbar` <b>this</b> `baz`.\n",
                     f"{head}{line}\nSee `foo\nbar\nbaz` <b>this</b> `qux` and `quux\n"):
            with self.subTest(text):
                self.assertEqual(through(text), [SLUG, "RB-other"])
        both = f"| `{alarm}` | page | x | y | [Open][repair] |\n\n[repair]: {name}\n\nSee also [RB-other](other.md).\n"
        self.assertEqual(through(head + both), [SLUG, "RB-other"])
        # A line read in full holds what it names and no more: another procedure, a file outside the index, a
        # longer id, another alarm's row, and a file the guide names on a line without the alarm.
        self.assertEqual(through(f"{head}| `{alarm}` | page | x | y | [RB-other](other.md) |\n"), ["RB-other"])
        for text in (f"{head}| `{alarm}` | page | x | y | [RB-third](missing.md) |\n",
                     f"{head}| `{alarm}s` | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| `a-{alarm}` | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| `{alarm}_2` | page | x | y | [{SLUG}]({name}) |\n",
                     f"{head}| `{alarm}` | page | x | y | Observation |\n\nElsewhere: [{SLUG}]({name}).\n",
                     f"{head}| `other-alarm` | page | x | y | [{SLUG}]({name}) |\n", "# Device\n",
                     f"{head}| `{alarm}` | page | `volume#<volume id>` | y | [RB-third](missing.md) |\n"
                     f"| `other-alarm` | ticket | x | y | [{SLUG}]({name}) |\n"):
            with self.subTest(text):
                self.assertEqual(through(text), [])
        # The catalog's row states the severity: a ticket alarm holds nothing through its guide.
        ticket = alarm_catalog((alarm, "ticket", "RB-route-device"))
        self.assertEqual(through(head + line, alarms=ticket), [])
        (self.root / guide).write_bytes((head + line).encode())
        reasons = self.check(guide_entry, tabletop, alarms=ticket)["open"]["runbooks"]
        self.assertFalse([why for why in reasons if "rung" in why])
        # A file named for an alarm's id names that alarm on every line that holds the file.
        named = alarm_catalog(("hold-device", "page", "RB-route-device"))
        (self.root / guide).write_bytes(f"{head}| `other-alarm` | ticket | x | y | [{SLUG}]({name}) |\n".encode())
        held = self.check(entry("RB-route-device", file=guide, kind="investigation", alarms=["hold-device"]), tabletop,
                          alarms=named)["open"]["runbooks"]
        self.assertTrue([why for why in held if "paging alarm hold-device asks of it through RB-route-device" in why])

    def test_the_committed_guides_route_each_paging_alarm_to_the_procedures_its_decision_row_links(self):
        catalog = json.loads(committed(ALARMS))
        entries = json.loads(committed(f"{rd.RUNBOOKS}index.json"))["entries"]
        by_id = {e["id"]: e for e in entries}
        files = {e["file"] for e in entries if e["kind"] == "procedure"}
        pairs = set()
        for row in catalog["rows"]:
            guide = by_id[row["runbook"]]
            if row["severity"] != "page" or guide["kind"] != "investigation":
                continue
            text = committed(guide["file"])
            line = next(line for alarm, line in table_lines(text) if alarm == row["id"])
            linked = linked_files(cells_of(line)[4], guide["file"]) & files
            # The check reaches exactly the procedures the row's procedure cell links, with no line unread.
            self.assertEqual(rd.routed(text, row["id"], files), linked, row["id"])
            pairs |= {(row["id"], file) for file in linked}
        self.assertEqual((len({alarm for alarm, _ in pairs}), len(pairs)), (12, 16))

    def test_an_unresolved_action_anchor_reads_stale_with_the_anchor_named(self):
        anchor = {"path": "scripts/readiness.py", "symbol": "def release_hold", "sha256": None}
        self.refuse(f"runbook {SLUG} is STALE: its action anchor scripts/readiness.py "
                    "'def release_hold' does not resolve", entry(actions=[anchor]))

    def test_an_action_anchor_in_test_code_reads_stale(self):
        path, symbol = TEST_ANCHOR["path"], TEST_ANCHOR["symbol"]
        # The source is small and declares the symbol, so the refusal is the placement's and no other.
        source = (ROOT / path).read_bytes()
        self.assertLess(len(source), rd.INPUT_LIMIT // 8)
        self.assertIn(symbol, mf.python_declarations(source.decode()))
        self.refuse(f"runbook {SLUG} is STALE: its action anchor {path} {symbol!r} does not resolve as production "
                    f"code: producer {path} is test code", entry(actions=[TEST_ANCHOR]))

    def test_a_rehearsal_names_its_executor_and_author(self):
        for blank in ({"executor": "  "}, {"author": "\t"}):
            self.refuse("rehearsal names no executor and author", entry(**rehearsed(self.body, **blank)))

    def test_a_rehearsal_executed_by_its_author_is_refused(self):
        for executor in ("operator-a", " Operator-A"):
            self.refuse(f"runbook {SLUG} was rehearsed by its author: a rehearsal counts only "
                        "when someone other than the author executes it",
                        entry(**rehearsed(self.body, executor=executor)))

    def test_entries_sharing_a_file_agree_on_verification_and_rehearsal(self):
        one = entry(**rehearsed(self.body))
        two = entry("RB-hold-store", **rehearsed(self.body))
        self.assertEqual(len(self.check(one, two)["runbooks"]), 2)
        differ = f"runbook entries {SLUG} and RB-hold-store of {RUNBOOK} differ"
        self.refuse(differ, one, entry("RB-hold-store"))
        other = entry("RB-hold-store", **rehearsed(self.body, record_sha256="e" * 64))
        self.refuse(differ, one, other)
        limited = {**rehearsed(self.body), "status": "VERIFIED WITH LIMITATIONS", "limitations": ["no release"]}
        self.refuse(differ, entry(**limited), entry("RB-hold-store", **{**limited, "limitations": ["no hold"]}))
        draft = {**rehearsed(self.body), "status": "DRAFT", "actions": [{**ANCHOR, "sha256": None}]}
        self.refuse(differ, one, entry("RB-hold-store", **draft))
        for field, value in (("verified_sha256", sha(self.body)), ("verified_revision", "c" * 40),
                             ("rungs", ["tabletop"]), ("paths", ["rb-hold-device"])):
            with self.subTest(field):
                self.assertEqual(len(self.check(entry(**{field: value}))["runbooks"]), 1)
                self.refuse(differ, entry(), entry("RB-hold-store", **{field: value}))

    def test_an_entry_takes_each_kind_rung_and_rehearsal_result_the_index_names(self):
        guide = "docs/runbooks/failover/RB-route-device.md"
        (self.root / guide).write_bytes(self.body)
        report = self.check(entry(file=guide, kind="investigation", rungs=["tabletop", "isolated-live", "game-day"]))
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT"})
        # The kind is the one the file's name states, as the README names a route guide `RB-route-<route>.md`: the
        # rung rule routes a paging alarm through a guide to the procedures, so a kind that does not fit the file
        # would take an entry out of that reading.
        self.refuse(f"runbook {SLUG} kind is investigation, but its file {RUNBOOK} is no route guide",
                    entry(kind="investigation"))
        self.refuse(f"runbook {SLUG} kind is procedure, but its file {guide} is a route guide", entry(file=guide))
        for odd in ("RB-route-device.md.bak", "RB-route-device", "RB-route-.md", "RB-route-a b.md"):
            with self.subTest(odd):
                (self.root / rd.RUNBOOKS / odd).write_bytes(self.body)
                self.refuse(f"runbook {SLUG} kind is investigation, but its file {rd.RUNBOOKS}{odd} is no route guide",
                            entry(file=rd.RUNBOOKS + odd, kind="investigation"))
                self.assertEqual(self.check(entry(file=rd.RUNBOOKS + odd))["runbooks"], {SLUG: "DRAFT"})
        for result in ("PARTIAL", "NOT_MET", "INVALID"):
            draft = {**rehearsed(self.body, result=result), "status": "DRAFT", "actions": [{**ANCHOR, "sha256": None}]}
            self.assertEqual(self.check(entry(**draft))["runbooks"], {SLUG: "DRAFT"}, result)

    def test_a_verified_entry_names_a_rehearsed_path_and_each_path_is_an_anchor_of_its_file(self):
        covered = {**rehearsed(self.body), "paths": ["rb-hold-device"]}
        self.assertEqual(self.check(entry(**covered), entry("RB-hold-store", **covered))["runbooks"],
                         {SLUG: "VERIFIED", "RB-hold-store": "VERIFIED"})
        self.refuse(f"runbook {SLUG} reads VERIFIED, but its rehearsal names no path of {RUNBOOK}",
                    entry(**{**rehearsed(self.body), "paths": []}))
        self.refuse(f"runbook {SLUG} paths ['release'] are no anchors of {RUNBOOK}",
                    entry(**{**rehearsed(self.body), "paths": ["rb-hold-device", "release"]}))

    def test_an_entry_shape_outside_the_index_contract_is_refused(self):
        for changes, message in (({"id": f"{RUNBOOK}#rb-hold-device"}, "is no slug"),
                                 ({"id": "RB hold"}, "is no slug"), ({"id": "-RB"}, "is no slug"),
                                 ({"id": ""}, "is no slug"), ({"id": None}, "is no slug"),
                                 ({"file": ""}, "names no file"), ({"file": None}, "names no file"),
                                 ({"file": "docs/x.md"}, "which is no file under docs/runbooks/failover/"),
                                 ({"file": "docs/runbooks/x.md"}, "which is no file under docs/runbooks/failover/"),
                                 ({"file": "docs/runbooks/failover/../../x.md"},
                                  "which is no file under docs/runbooks/failover/ in its own spelling"),
                                 ({"file": "docs/runbooks/failover/absent.md"},
                                  "which is no file under docs/runbooks/failover/ in its own spelling"),
                                 ({"file": "docs/runbooks/failover/../../../.."},
                                  "which is no file under docs/runbooks/failover/ in its own spelling"),
                                 ({"status": "VERIFIED", "actions": [dict(ACTION)]},
                                  "reads VERIFIED without a MET rehearsal"),
                                 ({"status": "DONE"}, "status is none of"),
                                 ({"rungs": ["live"]}, "rungs are no distinct list of"),
                                 ({"rungs": [["tabletop"]]}, "rungs are no distinct list of"),
                                 ({"rungs": ["tabletop", "tabletop"]}, "rungs are no distinct list of"),
                                 ({"rungs": {"tabletop": 1}}, "rungs are no distinct list of"),
                                 ({"limitations": "none"}, "paths and limitations are no lists of text"),
                                 ({"paths": "rb-hold-device"}, "paths and limitations are no lists of text"),
                                 ({"kind": "guide"}, "kind is neither procedure nor investigation"),
                                 ({"actions": {"path": "x"}}, "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"actions": {}}, "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"actions": [dict(ANCHOR)]}, "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"actions": [{**ANCHOR, "sha256": None}, {**ANCHOR, "sha256": None, "note": "x"}]},
                                  "actions are no ['path', 'sha256', 'symbol'] list"),
                                 ({"extra": 1}, "an entry is not"),
                                 ({"limitations": [" "]}, "paths and limitations are no lists of text"),
                                 ({"alarms": "a1"}, "alarms are no list of alarm ids"),
                                 ({"alarms": [" "]}, "alarms are no list of alarm ids"),
                                 ({"paths": [" "]}, "paths and limitations are no lists of text"),
                                 ({"verified_sha256": "f" * 63}, "verified_sha256 is neither null nor a SHA-256"),
                                 ({"verified_revision": "abc"}, "verified_revision is neither null nor a commit")):
            self.refuse(message, entry(**changes))
        self.refuse("a runbook id repeats", entry(), entry())
        for changes, message in (({"rehearsal": ["record_sha256", "executor", "author", "date", "result"]},
                                  "rehearsal is neither null nor"),
                                 ({"actions": [["path", "symbol", "sha256"]]}, "actions are no"),
                                 ({"verified_revision": 5}, "verified_revision is neither null nor a commit")):
            self.refuse(message, entry(**changes))
        self.refuse("malformed runbook index: an entry is not", list(entry()))
        self.refuse("malformed runbook index: the index is not", index=b'["index", "version", "entries"]')
        self.refuse("malformed alarm catalog: it holds no rows list", alarms=b'{"rows": ["a1"]}')
        (self.root / "docs/runbooks/failover/folder").mkdir()
        self.refuse("which is no file under docs/runbooks/failover/ in its own spelling",
                    entry(file="docs/runbooks/failover/folder"))
        self.refuse("it holds no rows list of {id, severity page or ticket",
                    alarms=alarm_catalog(("hold-device", "sev1", SLUG)))
        self.refuse("it holds no rows list", alarms=b"{}")
        self.refuse("malformed alarm catalog: it holds no rows list", alarms=alarm_catalog((" ", "page", SLUG)))
        for slug in (f"{RUNBOOK}#rb-hold-device", "#rb-a", "RB#x", RUNBOOK, "RB hold", " RB", "-RB", "", None):
            self.refuse("malformed alarm catalog: it holds no rows list", alarms=alarm_catalog(("a1", "page", slug)))
        self.refuse("malformed alarm catalog: an alarm id repeats",
                    alarms=alarm_catalog(("a1", "page", "RB-m"),
                                         ("a1", "page", SLUG)))
        self.refuse("alarm catalog repeats an object key", alarms=b'{"rows": [], "rows": []}')
        for index in (EMPTY_INDEX.replace(b"failover-runbooks", b"other"),
                      EMPTY_INDEX.replace(b'"entries": []', b'"entries": [], "extra": 1'),
                      EMPTY_INDEX.replace(b'"entries": []', b'"entries": {}'),
                      EMPTY_INDEX.replace(b'"sections": []', b'"sections": {}'),
                      EMPTY_INDEX.replace(b'"sections": [], ', b''), b'[]'):
            self.refuse("malformed runbook index: the index is not", index=index)

    def test_a_runbook_file_is_named_in_its_own_spelling_inside_the_runbook_directory(self):
        for path in ("docs/runbooks/failover/./hold-device.md", "docs/runbooks/failover//hold-device.md"):
            self.refuse("in its own spelling", entry(file=path))
        (self.root / "docs/runbooks/failover/link.md").symlink_to(self.root / "docs/x.md")
        self.refuse("which is no file under docs/runbooks/failover/ in its own spelling",
                    entry(file="docs/runbooks/failover/link.md"))
        (self.root / "docs/runbooks/failover/loop.md").symlink_to(self.root / "docs/runbooks/failover/loop.md")
        self.refuse("in its own spelling", entry(file="docs/runbooks/failover/loop.md"))
        (self.root / "docs/runbooks/failover/bytes.md").write_bytes(b'<a id="rb-x"></a>\n\xff\n')
        self.refuse("which is no UTF-8 text", entry(file="docs/runbooks/failover/bytes.md"))

    def test_a_pinned_alarm_catalog_lists_its_assumed_and_unstated_bases_under_monitors(self):
        slug = SLUG
        rows = [{"id": "a1", "severity": "ticket", "runbook": slug, "basis": {"condition.value": "assumed"}},
                {"id": "a2", "severity": "page", "runbook": slug, "basis": {"window.reports": "derived"}},
                {"id": "a3", "severity": "page", "runbook": slug},
                {"id": "a4", "severity": "page", "runbook": slug, "basis": None},
                {"id": "a5", "severity": "page", "runbook": slug, "basis": {}},
                {"id": "a6", "severity": "ticket", "runbook": slug,
                 "basis": {"window.reports": "derived", "condition.value": " Assumed"}}]
        report = self.check(entry(alarms=[r["id"] for r in rows]), alarms=json.dumps({"rows": rows}).encode())
        self.assertEqual(report["open"]["monitors"], [
            "alarm rows ['a1', 'a6'] carry basis assumed", "alarm rows ['a3', 'a4', 'a5'] state no basis",
            rd.STANDING["monitors"]])
        for basis in ("assumed", ["assumed"], {"condition.value": 3}, {"condition.value": " "}):
            row = {"id": "a1", "severity": "ticket", "runbook": slug, "basis": basis}
            self.refuse("malformed alarm catalog: a row's basis is neither null nor an object of labels",
                        alarms=json.dumps({"rows": [row]}).encode())

    def test_a_draft_entry_and_an_empty_catalog_keep_the_runbooks_gate_open(self):
        slug = SLUG
        record, ctx = self.pair(entry(alarms=["hold-device"]), alarms=alarm_catalog(("hold-device", "page", slug)))
        self.assertEqual(rd.check(record, ctx)["open"]["runbooks"], [f"runbook {slug} is DRAFT", STANDING])
        record["gates"]["runbooks"]["lifted"] = True
        self.refused(record, "gate runbooks is lifted", ctx)
        empty = self.check(entry(**rehearsed(self.body)), alarms=alarm_catalog())
        self.assertEqual(empty["open"]["runbooks"], ["the alarm catalog holds no row", STANDING])

    def test_every_ticket_row_without_an_entry_is_listed(self):
        alarms = alarm_catalog(("s", "ticket", "RB-s"),
                               ("t", "ticket", "RB-t"))
        report = self.check(entry(**rehearsed(self.body)), alarms=alarms)
        self.assertEqual(report["open"]["runbooks"], [
            "ticket alarm s names runbook RB-s, which has no index entry",
            "ticket alarm t names runbook RB-t, which has no index entry", STANDING])

    def test_an_entry_and_the_catalog_rows_that_link_it_name_each_other(self):
        slug = SLUG
        alarms = alarm_catalog(("a1", "page", slug), ("a2", "page", "RB-other"))
        self.refuse("names alarms ['a1', 'a2'], but the alarm catalog rows that link it are ['a1']",
                    entry(alarms=["a1", "a2"]), alarms=alarms)
        self.refuse("names alarms [], but the alarm catalog rows that link it are ['a1']", entry(), alarms=alarms)
        # An entry no row names holds no alarms, of either kind: a procedure and an investigation guide are each
        # admitted with none and refused with the alarm of a row that names another runbook.
        guide, other = "docs/runbooks/failover/RB-route-device.md", alarm_catalog(("a1", "ticket", "RB-other"))
        (self.root / guide).write_bytes(self.body)
        for unlinked in (entry(), entry(file=guide, kind="investigation")):
            with self.subTest(unlinked["kind"]):
                unnamed = self.check(unlinked, alarms=other)
                self.assertEqual(unnamed["runbooks"], {SLUG: "DRAFT"})
                self.assertEqual(unnamed["alarm_cross_check"], "checked: 1 alarm rows against 1 index entries")
                self.refuse("names alarms ['a1'], but the alarm catalog rows that link it are []",
                            {**unlinked, "alarms": ["a1"]}, alarms=other)

    def test_a_verified_entry_needs_a_met_tabletop_rehearsal_with_its_paths(self):
        for changes, rehearsal, message in (
                ({}, {"result": "NOT_MET"}, "reads VERIFIED without a MET rehearsal"),
                ({}, {"result": "PARTIAL"}, "reads VERIFIED without a MET rehearsal"),
                ({"rehearsal": None}, {}, "reads VERIFIED without a MET rehearsal"),
                ({"rungs": ["isolated-live"]}, {}, "reads VERIFIED without the tabletop rung"),
                ({"paths": []}, {}, f"reads VERIFIED, but its rehearsal names no path of {RUNBOOK}"),
                ({"limitations": ["no release"]}, {}, "reads VERIFIED with limitations"),
                ({"verified_sha256": None}, {}, "reads VERIFIED without a verified digest and revision"),
                ({"verified_revision": None}, {}, "reads VERIFIED without a verified digest and revision"),
                ({"status": "VERIFIED WITH LIMITATIONS"}, {}, "reads VERIFIED WITH LIMITATIONS without limitations"),
                ({"status": "VERIFIED WITH LIMITATIONS", "limitations": ["no release"]}, {"result": "PARTIAL"},
                 "reads VERIFIED WITH LIMITATIONS without a MET rehearsal")):
            self.refuse(f"runbook {SLUG} {message}",
                        entry(**{**rehearsed(self.body, **rehearsal), **changes}))
        limited = {**rehearsed(self.body), "status": "VERIFIED WITH LIMITATIONS",
                   "limitations": ["the release path is unrehearsed"]}
        self.assertEqual(self.check(entry(**limited))["runbooks"],
                         {SLUG: "VERIFIED WITH LIMITATIONS"})
        partial = {**rehearsed(self.body, result="PARTIAL"), "status": "DRAFT", "actions": [{**ANCHOR, "sha256": None}]}
        self.assertEqual(self.check(entry(**partial))["runbooks"], {SLUG: "DRAFT"})
        for rehearsal, message in (({"date": "2099-13-45"}, "rehearsal date is no YYYY-MM-DD calendar date"),
                                   ({"date": "20261121"}, "rehearsal date is no YYYY-MM-DD calendar date"),
                                   ({"result": "PASSED"}, "rehearsal result is none of"),
                                   ({"record_sha256": "d" * 63}, "rehearsal record_sha256 is no SHA-256"),
                                   ({"executor": " "}, "rehearsal names no executor and author handle"),
                                   ({"author": ""}, "rehearsal names no executor and author handle"),
                                   ({"extra": 1}, "rehearsal is neither null nor")):
            self.refuse(message, entry(**rehearsed(self.body, **rehearsal)))

    def test_heading_anchors_follow_the_rendered_slugs(self):
        content = "## Steps\n## Steps\n## Title ##\n```\n# fenced\n```\n## [Link](http://x) text\n## C#\n"
        self.assertEqual(rd.anchors(content), {"steps", "steps-1", "title", "link-text", "c"})
        links = "## [Restore](manual_(ops))\n## [Release](manual_(staging).md) now\n## [Open](x(y) end\n"
        self.assertEqual(rd.anchors(links), {"restore", "release-now", "openxy-end"})
        collisions = "# Foo\n\n# Foo\n\n# Foo-1\n\n# Bar-1\n\n# Bar\n\n# Bar\n\n# Foo\n"
        self.assertEqual(rd.anchors(collisions), {"foo", "foo-1", "foo-1-1", "bar-1", "bar", "bar-2", "foo-2"})
        hidden = ('````\n<a id="in-fence"></a>\n```\n# still fenced\n````\n'
                  '`<a id="in-code">` <!-- <a id="in-note"> -->\n## Real {#custom}\n<a name="live"></a>\n')
        self.assertEqual(rd.anchors(hidden), {"real-custom", "live"})
        self.assertEqual(rd.anchors("##" + " " * 20000 + "Wide   gap" + " " * 20000 + "#\n"), {"wide---gap"})
        comment = ('<!--\n# Hidden\n<a id="hidden"></a>\n```\n-->\n# Shown\n  <!-- note -->\n# After\n'
                   'text <!--\n# Still shown\n')
        self.assertEqual(rd.anchors(comment), {"shown", "after", "still-shown"})
        spans = '```span``` text\n# Visible\n```\n# fenced\n```\n~~~ `info`\n# tilde fenced\n~~~\n# Last\n'
        self.assertEqual(rd.anchors(spans), {"visible", "last"})

    def test_an_anchor_after_a_comment_or_code_span_on_its_line_counts_nothing(self):
        for line, shown in (('<!----> <a id="v"> <!-- <a id="h"> -->', set()),
                            ('--> <!-- <a id="h"> --> <a id="v">', set()),
                            ('text <!--<a id="v">', set()),
                            ('text <!-- note --><a id="v">', set()),
                            ("# Use `code`", {"use-code"}),
                            ('text `<a id="h">` <a id="v">', set()),
                            ('`` open ` <a id="v">', set()),
                            ('` <a id="v"> `` <a id="w">', set()),
                            ('`a` <a id="v"> `b`', set()),
                            ('text ` open\n`<a id="h">` <a id="v">', set()),
                            ('text <a id="v"> `', set()),
                            ('x <!--<a id="v">', set()),
                            ('<!-- <!---> <a id="v"> <!-- note -->', set()),
                            ('`` <a id="h"> ```a`` <a id="v">', set()),
                            ("# Matrix x", {"matrix-x"})):
            self.assertEqual(rd.anchors(line + "\n"), shown, line)
        self.assertIn("out", rd.anchors("## ##\n# Out\n"))

    def test_a_fence_or_comment_block_hides_its_opening_line_and_closes_only_on_its_own_mark(self):
        for content in ("~~~\n# fenced\n```\n# still fenced\n~~~\n# Out\n",
                        "```\n# fenced\n``` info\n# still fenced\n```\n# Out\n",
                        "````\n# fenced\n ```\n# still fenced\n````\n# Out\n",
                        "```\n# fenced\n ```\n# Out\n",
                        '~~~ <a id="in-info">\n# fenced\n~~~\n# Out\n',
                        '<!-- <a id="in-opener">\n# Hidden\n-->\n# Out\n',
                        " ``` `code` text\n# Out\n"):
            self.assertEqual(rd.anchors(content), {"out"}, content)

    def test_an_explicit_anchor_counts_on_a_line_indented_under_four_columns_past_its_markers(self):
        anchor = '<a id="release"></a>'
        # Each line renders as an indented code block, alone or inside the list item or quote its marker opens.
        for code in (f"    {anchor}", f"\t{anchor}", f"  \t{anchor}", f"-     {anchor}", f">     {anchor}",
                     "> " * 40 + f"    {anchor}", f"    printed\u2028{anchor}"):
            self.assertEqual(rd.anchors(f"# Shown\n\n{code}\n"), {"shown"}, code)
        for shown in (f"   {anchor}", f"- {anchor} step", f"-    {anchor} step", f"1. {anchor} step",
                      f"> {anchor} quoted", f">    {anchor}", "> " * 40 + anchor):
            self.assertEqual(rd.anchors(f"# Shown\n\n{shown}\n"), {"shown", "release"}, shown)
        # The rule reads the line alone, so a continuation line and list content indented four columns, which
        # render the anchor, define none; the anchor on the item's marker line counts.
        self.assertEqual(rd.anchors(f"Text.\n    {anchor}\n"), set())
        self.assertEqual(rd.anchors(f"1. Step one.\n\n    {anchor}\n"), set())
        self.assertEqual(rd.anchors(f"# A\r\n{anchor}\r# B\n"), {"a", "release", "b"})

    def test_an_explicit_anchor_counts_only_where_its_whole_open_tag_leads_the_line(self):
        # Nothing earlier on its line can own a tag that leads it. The page shows each tag below as code or as part
        # of a link, an image or another tag, and each follows other content on its line.
        for owned in ('<a href="`"></a> `<a id="y"></a>`', '<a title="<!--"></a> `--> <a id="y"></a>`',
                      '<http://a/`b> `<a id="y"></a>`', "<img alt='<a id=\"y\">'>", '[t](u "`") `<a id="y"></a>`',
                      '[t](<a id="y">)', "[t](u '<a id=\"y\">')", '![<a id="y"></a>](u)', '[foo]: <a id="y">',
                      'see \\` then `use <a id="y"></a> here`', '\\<a id="y"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{owned}\n"), {"shown"}, owned)
        # The page shows each anchor below. It follows other content on its line, and counts once it leads one.
        for later in ('step <a id="y"></a>', '`c` <a id="y"></a>', '<!-- c --><a id="y"></a>',
                      '\\\\<a id="y"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{later}\n"), {"shown"}, later)
        self.assertEqual(rd.anchors('<a id="y"></a><a id="x"></a>\n'), {"y"})
        self.assertNotIn("y", rd.anchors('## <a id="y"></a>Title\n'))
        for leading in ('<a id="y"></a> step', '1. <a id="y"></a> Run `fleetctl drain`', '<a\tid="y"></a>',
                        '<a\x0cid="y"></a>', '<a id="y"\t>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{leading}\n"), {"shown", "y"}, leading)
        self.assertEqual(rd.anchors('<a id="x`y`"></a>\n<a id="id-\u00e9"></a>\n'), {"x`y`", "id-\u00e9"})

    def test_a_comment_closes_on_the_dashes_of_its_own_opener(self):
        anchor = '<a id="release"></a>'
        # `<!-->` and `<!--->` are whole comments and open no block: the line after one stays visible.
        for whole in ("<!-->", "<!--->", "   <!--->"):
            self.assertEqual(rd.anchors(f"{whole}\n{anchor}\n"), {"release"}, whole)
        for opened in ("<!--", "<!---", "<!-- note"):
            self.assertEqual(rd.anchors(f"{opened}\n{anchor}\n-->\n# Shown\n"), {"shown"}, opened)

    def test_a_fence_closes_on_a_run_at_the_start_of_a_line(self):
        # The run at column 0 ends the list item and opens a fence of its own, which holds the tag.
        self.assertEqual(rd.anchors('- ```sh\n  cmd\n```\n<a id="fake"></a>\n```\n'), set())
        # A fence run stands behind at most three spaces, and only spaces and tabs follow a closing one: a run
        # behind a tab, or before a no-break space or a form feed, is a line of the block it stands in.
        anchor = '<a id="release"></a>'
        for inside in ("\t```", "```\u00a0", "```\x0c", "    ```"):
            self.assertEqual(rd.anchors(f"```\n{inside}\n{anchor}\n```\n"), set(), inside)
        self.assertEqual(rd.anchors(f"```\nx\n``` \t\n{anchor}\n"), {"release"})
        self.assertEqual(rd.anchors(f"\t```\n{anchor}\n"), {"release"})

    def test_the_scan_reads_each_line_alone_and_keeps_no_quote_list_or_paragraph_structure(self):
        anchor = '<a id="release"></a>'
        # The page shows each tag below as code or hides it in a comment. The scan counts it: the fence, comment
        # block, code span or comment opens behind a marker or on an earlier line, out of the line's sight.
        for unseen in (f"> ```\n> {anchor}\n> ```\n", f"> <!--\n> {anchor}\n> -->\n",
                       f"A <!-- note\n{anchor}\n-->\n", f"Run `the\n{anchor}\n` step\n"):
            self.assertEqual(rd.anchors(unseen), {"release"}, unseen)
        # The run that closes a fence opened on a marker line opens one in the scan, which hides the heading after.
        self.assertEqual(rd.anchors(f"- ```\n  {anchor}\n  ```\n\n# Steps\n"), {"release"})
        # A fence run behind a tab or four spaces opens a fence inside a list item and none at the top level. The
        # scan reads it as none in both, so it counts the lines of the item's fence that stand under four columns.
        self.assertEqual(rd.anchors(f"- Release the hold:\n\t```sh\n  {anchor}\n  # release the hold\n\t```\n"),
                         {"release", "release-the-hold"})
        self.assertEqual(rd.anchors(f"- Step\n    ```\n  {anchor}\n    ```\n"), {"release"})
        self.assertEqual(rd.anchors(f"- Step\n\n    ```sh\n    {anchor}\n    # comment\n    ```\n"), set())
        # The page closes an item's fence on a run behind a tab or four spaces, and where the item ends. The scan
        # closes it on the next run at the start of a line, and from there reads the fenced block after it as text.
        for closed in ("\t```\n", "    ```\n", "\nAfter the list.\n\n"):
            self.assertEqual(rd.anchors(f"- Step\n  ```\n  cmd\n{closed}```\n{anchor}\n```\n"), {"release"}, closed)
        self.assertEqual(rd.anchors("- Hold:\n  ```\n  fleetctl hold\n\t```\n```\n# drain the host\n```\n"),
                         {"drain-the-host"})
        self.assertEqual(rd.anchors(f"- Step\n  ```\n  cmd\n  ```\n\n```\n{anchor}\n```\n<a id=\"real\"></a>\n"),
                         {"real"})
        # A raw HTML block holds its lines up to the next blank line, or up to its closing tag when `<pre>` opens
        # it. The page shows an ATX line inside it as text and opens no fence on a run inside it. The scan reads the
        # ATX line as a heading and opens a fence on the run, which the next run then closes.
        self.assertEqual(rd.anchors(f"<details>\n```\n</details>\n\n```\n{anchor}\n```\n"), {"release"})
        self.assertEqual(rd.anchors("<pre>\n\n## Release the hold\n</pre>\n"), {"release-the-hold"})
        self.assertEqual(rd.anchors("<details>\n<summary>Release</summary>\n## Release the hold\n</details>\n"),
                         {"release-the-hold"})
        self.assertEqual(rd.anchors('# Steps\n\n<a id="hold"/>\n## Hold the device\n'),
                         {"steps", "hold", "hold-the-device"})
        self.assertEqual(rd.anchors("<details>\n<summary>Release</summary>\n\n## Release the hold\n</details>\n"),
                         {"release-the-hold"})
        # A lone complete tag opens such a block on a line that continues no paragraph: after a heading and on the
        # file's first line, as after a blank line. Continuing a paragraph, it opens none, and both read the heading.
        for led in ("# Steps\n", "", "Text\n"):
            self.assertLessEqual({"hold", "hold-the-device"}, rd.anchors(f'{led}<a id="hold"/>\n## Hold the device\n'))
        # A comment block closes on the line holding `-->`, wherever on the line it stands.
        self.assertEqual(rd.anchors(f"<!--\ntext -->\n{anchor}\n"), {"release"})
        # A quote changes no state of the scan: after a quoted fence, closed or left open, and after an item's
        # fence that opens and closes behind four columns, a top-level fence hides its lines in both.
        for before in ("> ```\n> x\n> ```\n\n", "> ```\n> x\n\n", "- Step\n\n    ```\n    x\n    ```\n\n"):
            self.assertEqual(rd.anchors(f"{before}```\n{anchor}\n```\n"), set(), before)
        # The page slugs a heading's rendered text, and the scan its source text, which keeps a tag, emphasis
        # markers and an entity.
        self.assertEqual(rd.anchors("## <em>Restore</em>\n## _Restore_ now\n## A &amp; B\n"),
                         {"emrestoreem", "_restore_-now", "a-amp-b"})
        # The page shows each anchor below, and the scan reads its line as comment or as a marker's content.
        self.assertEqual(rd.anchors(f"\\<!-- {anchor} -->\n"), set())
        self.assertEqual(rd.anchors("> # Quoted\n- # Listed\n"), set())

    def test_a_tag_counts_only_when_the_rest_of_it_is_a_whole_open_tag(self):
        # The page shows each line below as text: the tag is never closed, or what follows its id is no attribute.
        for broken in ('<a id="x"', '<a id="x"--> text', '<a id="x" =1>', '<a id="x" <b>', '<a `c` id="x"></a>',
                       '<a <!-- c --> id="x"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{broken}\n"), {"shown"}, broken)
        # A no-break space, a vertical tab and a non-ASCII attribute name stand outside the tag grammar.
        for foreign in ('<a\u00a0id="x"></a>', '<a id="x"\u00a0>', '<a id="x" d\u00e9>', '<a\x0bid="x"></a>'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{foreign}\n"), {"shown"}, foreign)
        # The page's id is `q&x`, so the source's spelling names no anchor.
        self.assertEqual(rd.anchors('# Shown\n\n<a id="q&amp;x"></a>\n'), {"shown"})
        for whole in ('<a id="x" href="#u">link</a>', '<a id="x"/>', '<a id="x" hidden></a>',
                      "<a id=\"x\" title='t' data-n=1 ></a>", '<a  id="x">'):
            self.assertEqual(rd.anchors(f"# Shown\n\n{whole}\n"), {"shown", "x"}, whole)
        self.assertEqual(rd.anchors('<a id="y" ' + "a=1 " * 100000 + ">\n"), {"y"})
        self.assertEqual(rd.anchors('<a id="x"' + " a" * 300000 + "\n"), set())
        self.assertEqual(rd.anchors("> " * 100000 + '    <a id="x"></a>\n'), set())

    def test_heading_anchors_scan_long_unclosed_delimiters_in_linear_time(self):
        line = "text " + "<!--" * 100000 + '<a id="after-comments">' + "`" * 3 + " `` " * 50000 + "\n"
        heading = "# " + "[" * 100000 + "[a](" * 50000 + " Tail\n"
        self.assertEqual(rd.anchors(line + heading + '<a name="end"></a>\n'),
                         {"a" * 50000 + "-tail", "end"})

    def test_a_rehearsal_path_names_an_anchor_the_index_sees_rendered(self):
        (self.root / RUNBOOK).write_bytes(b'<!--\n<a id="rb-hold-device"></a>\n-->\n# Shown\n')
        self.refuse(f"runbook {SLUG} paths ['rb-hold-device'] are no anchors of {RUNBOOK}",
                    entry(paths=["rb-hold-device"]))
        self.assertEqual(self.check(entry(paths=["shown"]))["runbooks"], {SLUG: "DRAFT"})
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\n    <a id="rb-hold-device"></a>\n')
        self.refuse(f"runbook {SLUG} paths ['rb-hold-device'] are no anchors of {RUNBOOK}",
                    entry(paths=["rb-hold-device"]))
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\n   <a id="rb-hold-device"></a>\n')
        self.assertEqual(self.check(entry(paths=["rb-hold-device"]))["runbooks"], {SLUG: "DRAFT"})
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\nStep <a id="rb-hold-device"></a>\n')
        self.refuse(f"runbook {SLUG} paths ['rb-hold-device'] are no anchors of {RUNBOOK}",
                    entry(paths=["rb-hold-device"]))
        (self.root / RUNBOOK).write_bytes(b'# Shown\n\n<a id="rb-hold-device"></a> Step\n')
        self.assertEqual(self.check(entry(paths=["rb-hold-device"]))["runbooks"], {SLUG: "DRAFT"})

    def test_a_rehearsal_path_the_file_lacks_is_refused(self):
        self.refuse(f"runbook {SLUG} paths ['rb-gone'] are no anchors of {RUNBOOK}", entry(paths=["rb-gone"]))
        self.assertEqual(self.check(entry(paths=["rb-hold-store"]))["runbooks"], {SLUG: "DRAFT"})
        (self.root / RUNBOOK).write_bytes(b"# Steps\n\n# Steps\n\n# Steps-1\n")
        self.assertEqual(self.check(entry(paths=["steps-1-1"]))["runbooks"], {SLUG: "DRAFT"})

    def test_one_runbook_file_serves_several_slugs_and_any_slug_form_reads_as_an_id(self):
        alarms = alarm_catalog(("a1", "page", SLUG), ("a2", "ticket", "RB-hold-store"), ("a3", "page", "rb_9"))
        report = self.check(entry(alarms=["a1"]), entry("RB-hold-store", alarms=["a2"]), entry("rb_9", alarms=["a3"]),
                            alarms=alarms)
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT", "RB-hold-store": "DRAFT", "rb_9": "DRAFT"})
        self.assertEqual(report["alarm_cross_check"], "checked: 3 alarm rows against 3 index entries")

    def test_entries_sharing_a_file_name_the_same_actions(self):
        one, other = {**ANCHOR, "sha256": None}, {"path": "scripts/readiness.py", "symbol": "def judge", "sha256": None}
        report = self.check(entry(actions=[one, other]), entry("RB-hold-store", actions=[one, other]))
        self.assertEqual(report["runbooks"], {SLUG: "DRAFT", "RB-hold-store": "DRAFT"})
        # One file is one text, so each of its entries anchors the same sources, in one order.
        for actions in ([other], [one, other], [other, one], []):
            with self.subTest(actions):
                self.refuse(f"runbook entries {SLUG} and rb_9 of {RUNBOOK} differ in {list(rd.SHARED)}",
                            entry(actions=[one]), entry("RB-hold-store", actions=[one]), entry("rb_9", actions=actions))

    def test_a_production_source_a_runbook_cites_by_path_is_anchored_by_its_entry(self):
        one = {**ANCHOR, "sha256": None}
        reader = {"path": "scripts/hit-gate.py", "symbol": "def read_open", "sha256": None}
        store = {"path": "crates/kestrike/src/storage/store/dynamo.rs", "symbol": "pub fn text", "sha256": None}

        def cited(text, *actions):
            (self.root / RUNBOOK).write_bytes(self.body + text)
            return entry(actions=list(actions or [one]))

        def loose(*cites):
            return f"runbook {SLUG} cites the production sources {sorted(cites)}, which no action of its entry anchors"

        # A production source cited by its path from the repository's root or by the tail of that path, in a code
        # span, a link, a fenced command or bare, asks for an anchor in that file; an anchor in another file does
        # not answer for it.
        gate_py, url_py = "scripts/hit-gate.py", "example.com/tree/scripts/hit-gate.py"
        for text, cite, anchor in ((b"The reader is `scripts/hit-gate.py`, `def read_open`.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.py.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.py... and the rest.\n", gate_py, reader),
                                   # A span stands between the texts on its two sides, so a bracket ahead of
                                   # it and a colon behind it end no label.
                                   (b"Step [2]`x`: run scripts/hit-gate.py.\n", gate_py, reader),
                                   # A `<` inside a code span opens no tag, so the text from it to a `>` on
                                   # the next line is read line by line, as the code and the text it is.
                                   (b"Run `cmd < in.txt` and then\n`python3 scripts/hit-gate.py > out.txt`.\n", gate_py,
                                    reader),
                                   # Nor does such a `<` carry its line on: the text ahead of it and the
                                   # text behind the `>` are no one line, and the name ahead of it is read.
                                   (b"See scripts/hit-gate.py and `a <b`\n> c\n", gate_py, reader),
                                   # Nor does a `<` inside a fenced block, where the lines of the block count
                                   # as fenced.
                                   (b"```\ncat < in.txt\npython3 scripts/hit-gate.py > out.txt\n```\n", gate_py,
                                    reader),
                                   (b"It is in scripts/hit-gate.py", gate_py, reader),
                                   (b"See [the reader](../../../scripts/hit-gate.py).\n", gate_py, reader),
                                   (b"```\nsed -n 1,5p ./scripts/hit-gate.py:12\n```\n", gate_py, reader),
                                   (b"See scripts/hit&#45;gate.py and scripts%2Fhit-gate.py.\n", gate_py, reader),
                                   (b"See scripts/hit\\-gate.py.\n", gate_py, reader),
                                   (b"See scripts/hit-\x01gate.py.\n", gate_py, reader),
                                   (b"See `scripts/hit-\x7fgate.py`.\n", gate_py, reader),
                                   (b"```\ncat scripts/hit-gate\x1f.py\n```\n", gate_py, reader),
                                   (b"See scripts/hit-*gate*.py and `x`.\n", gate_py, reader),
                                   (b"See scripts/hit-[gate](https://example.com).py.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.*py*.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.`py`.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.[py](x).\n", gate_py, reader),
                                   (b"See scripts/hit-gate.p**y**.\n", gate_py, reader),
                                   (b"See scripts/hit-gate.[p]y.\n", gate_py, reader),
                                   (b"See [the reader](https://example.com/blob/main/scripts/hit-gate.py).\n",
                                    "example.com/blob/main/scripts/hit-gate.py", reader),
                                   (b"See https://example.com/tree/scripts/hit-gate.py#L10 for it.\n", url_py, reader),
                                   (b"See https://example.com/tree/scripts/hit-gate.py.\n", url_py, reader),
                                   (b"See `https://example.com/tree/scripts/hit-gate.py`, then go on.\n", url_py,
                                    reader),
                                   (b"See .../scripts/hit-gate.py.\n", ".../scripts/hit-gate.py", reader),
                                   (b"See `.../store/dynamo.rs`.\n", ".../store/dynamo.rs", store),
                                   (b"See `crates/kestrike/.../store/dynamo.rs`.\n",
                                    "crates/kestrike/.../store/dynamo.rs", store),
                                   (b"See `kestrike/.../store/dynamo.rs`.\n", "kestrike/.../store/dynamo.rs",
                                    store),
                                   (b"It is installed at /opt/kestrike/scripts/hit-gate.py.\n",
                                    "opt/kestrike/scripts/hit-gate.py", reader),
                                   (b"See `no/scripts/hit-gate.py`.\n", "no/scripts/hit-gate.py", reader),
                                   (b"```\ncurl https://example.com/raw/scripts/hit-gate.py?plain=1\n```\n",
                                    "example.com/raw/scripts/hit-gate.py", reader),
                                   (b"```\ncurl https://example.com/blob/main/scripts/hit%2Dgate.py\n```\n",
                                    "example.com/blob/main/scripts/hit-gate.py", reader),
                                   (b"```\ncat scripts/hit&#45;gate.py scripts\\/hit-gate.py\n```\n", gate_py,
                                    reader),
                                   (b"The key is built in `storage/store/dynamo.rs`, `fn text`.\n",
                                    "storage/store/dynamo.rs", store),
                                   (b"See `store/dynamo.rs`.\n", "store/dynamo.rs", store),
                                   (b"See `kestrike/src/storage/store/dynamo.rs`.\n",
                                    "kestrike/src/storage/store/dynamo.rs", store)):
            with self.subTest(text):
                self.refuse(loose(cite), cited(text))
                self.assertEqual(self.check(cited(text, one, anchor))["runbooks"], {SLUG: "DRAFT"})
        # A tab and a form feed show as white space on the page, so each ends a name as a blank does, also on a line
        # that is read as `decoded` for another character of it.
        for text in (b"See scripts/hit-\tgate.py.\n", b"See scripts/\x0chit-gate.py.\n",
                     b"```\ncat scripts/\thit-gate.py\n```\n", b"See 50% of scripts/hit-\tgate.py.\n",
                     b"See scripts/\x01hit-\tgate.py.\n",
                     # A character reference for either reads as the white space it decodes to.
                     b"See scripts/hit-&#9;gate.py.\n", b"See scripts/hit-&Tab;gate.py.\n",
                     b"See scripts/&#12;hit-gate.py.\n",
                     # The text on both sides of a tag that runs over a line end is read with the same blanks.
                     b"See scripts/hit-gate.\t<span\n></span>py.\n", b"See scripts/hit-gate.&#9;<span\n></span>py.\n",
                     b"See scripts/hit-gate.\x0c<!--\n-->py.\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})
        # A percent escape is no white space: `%09` spells a byte of a path, which the page shows as written in
        # text and a destination resolves, so it is dropped with the other unseen characters and the name reads
        # through it.
        for text, cite in ((b"See scripts/hit-%09gate.py.\n", gate_py),
                           (b"See https://example.com/scripts/hit-%0Cgate.py.\n", "example.com/scripts/hit-gate.py")):
            with self.subTest(text):
                self.refuse(loose(cite), cited(text))
        self.refuse(loose("scripts/acceptance.py", "scripts/hit-gate.py"),
                    cited(b"Both `scripts/hit-gate.py` and `scripts/acceptance.py` judge it.\n"))
        # The one closed anchor that may lead a line in plain text shows nothing, so a path in its `id` is no
        # citation, and a path behind it is one.
        self.assertEqual(self.check(cited(b'<a id="scripts/hit-gate.py"></a>\n'))["runbooks"], {SLUG: "DRAFT"})
        self.assertEqual(self.check(cited(b'- <a name="scripts/hit-gate.py"></a> Step one.\n'))["runbooks"],
                         {SLUG: "DRAFT"})
        self.refuse(loose(gate_py), cited(b'<a id="reader"></a> See scripts/hit-gate.py.\n'))
        # A line that names a source file keeps to plain text, so that the page shows no path the line spells
        # another way: under a tag, a comment, a link with an escape or a title, or a character outside ASCII the
        # entry is refused, whatever it anchors. A line inside a fenced block is code and is read as written.
        for text in (b"See [the reader](../../../scripts/hit%2Dgate.py).\n",
                     b"See [the reader](scripts/hit&#45;gate.py).\n", b"See [the reader](scripts/hit\\-gate.py).\n",
                     b"See scripts/<b>hit</b>-gate<!-- -->.py.\n", b'See scripts/hit-<span title=">">gate</span>.py.\n',
                     b"See scripts/hit-gate.<b>py</b>.\n", b'See scripts/hit-gate.<span title="a>b">py</span>.\n',
                     b"See scripts/hit-gate.<!-- a > b -->py.\n",
                     b"See scripts/hit-gate.[p][ref]y.\n\n[ref]: https://example.com\n",
                     b"See scripts/hit-gate.[p][]y.\n", b'See scripts/hit-gate.[p](x "The title")y.\n',
                     b"See scripts/hit-gate.[p](x(a)b)y.\n", b"See scripts/hit-gate.[p](<x y>)y.\n",
                     b"See scripts/hit-gate.p<!--\n-->y.\n", b"See scripts/hit-gate<!--\nnote\n-->.py.\n",
                     b"See scripts/hit-gate.p<!--\n--><!--\n-->y.\n", b"See scripts/hit-gate.p<!--\n--><b></b>y.\n",
                     # A comment or a tag over a line end carries its line on through the text behind it and
                     # through every comment and tag that opens there, each tag read to its first `>` or with
                     # its quoted values whole, whichever reads it.
                     b"See scripts/hit-gate.<!--\n-->p<!--\n-->y.\n",
                     b'See scripts/hit-gate.<span\n title="x">p</span><span\n title="y">y</span>.\n',
                     b"See scripts/hit-gate.<!--\n-->p<b></b><!--\n-->y.\n",
                     b'See scripts/hit-gate.p<!--\n--><b title="a>b"></b>y.\n',
                     b"See scripts/hit-gate.p<!--\n--><b title=don't></b>y. It's > 5.\n",
                     b'See scripts/hit-gate.<!--\n-->p<b title="a<b"></b><!--\n-->y.\n',
                     b'See scripts/hit-gate.p<span title=">\n"></span>y.\n',
                     b"See scripts/hit-gate.p<span title=don't\n></span>y.\n",
                     b"See scripts/hit-gate.<span\n>py</span>.\n", b"See scripts/hit-<b\n>gate</b>.py.\n",
                     b"See scripts/hit-gate.[p](a(b(c)))y.\n", b'See scripts/hit-gate.[p](x ")")y.\n',
                     b"See scripts/hit-gate.[p](\nx)y.\n", b"See scripts/hit-gate.p[y][\nref].\n",
                     b'See [the reader](scripts/hit-gate.py "The reader").\n',
                     b"See ![x](a.png) and scripts/hit-gate.py.\n",
                     "See scripts/hit-gate.py \u2014 the reader.\n".encode(), b"<!-- scripts/hit-gate.py -->\n",
                     # The address in a tag's `href` resolves without the tab and the line feed inside it,
                     # which a browser drops, so a name that one of them splits, or a form feed, as written or
                     # as a character reference, is a name on its line. An inline link that spells one in its
                     # destination is held by the same reading of its line.
                     b'See <a href="../../../scripts/hit-gate.p&#9;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&Tab;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p\ty">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&#10;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&NewLine;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p&#12;y">the reader</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p\x0cy">the reader</a>.\n',
                     b"See [the reader](../../../scripts/hit-gate.p&#9;y).\n",
                     b"See [the reader](../../../scripts/hit-gate.&#10;rs).\n",
                     # A tag that holds a line end is read by its own text too: the address in an `href` on
                     # the line behind the one its tag opens on names the file, split or whole, where the
                     # text on the tag's two sides names none, and so does an address that holds the line end,
                     # which a browser drops. A comment that holds a line end is read the same way.
                     b'See <a\nhref="../../../scripts/hit-gate.p&#9;y">the reader\n</a>.\n',
                     b'See <a\nhref="../../../scripts/hit-gates.py">the reader\n</a>.\n',
                     b'See <a href="../../../scripts/hit-gate.p\ny">the reader</a>.\n',
                     b"<!--\nSee scripts/hit-gate.py.\n-->\n",
                     # The reading that keeps a line feed still counts: with the line feed dropped the quoted
                     # value closes, and the tag takes the name out with it.
                     b'See <a title="&#10;scripts/hit-gate.p<i>y">the reader</a>.\n'):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + 1}", cited(text, *actions))
        # A link whose destination is a local path that ends in `.rs` or `.py`, before any query or fragment, names
        # a file git tracks at that path from the runbook's directory: the destination is resolved, never matched
        # by its tail, so a misspelled name, a file name alone and a path through a directory that does not exist
        # are each refused, whatever the entry anchors. A destination with a scheme or a host, a link spelled
        # inside a code span and a path in ordinary text keep the rule that a path naming no file asks for nothing.
        here = "docs/runbooks/failover/"
        for text, missing in ((b"See [the reader](../../../scripts/hit-gates.py).\n", "scripts/hit-gates.py"),
                              (b"See [the reader](scripts/hit-gates.py#L10) and `x`.\n", here + "scripts/hit-gates.py"),
                              (b"See [it](../../../crates/kestrike/src/storage/store/dynamos.rs).\n",
                               "crates/kestrike/src/storage/store/dynamos.rs"),
                              (b"See [the reader][r].\n\n[r]: ../../../scripts/hit-gates.py\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n   [r]: scripts/hit-gates.py#L10\n", here + "scripts/hit-gates.py"),
                              (b"See [the reader](../../../scripts/hit-gates.py#L10:20).\n", "scripts/hit-gates.py"),
                              (b"See [the reader](../../../scripts/hit-gates.py?plain=1#L10).\n",
                               "scripts/hit-gates.py"),
                              (b"See [the reader](hit-gate.py).\n", here + "hit-gate.py"),
                              (b"See [the reader](../../../missing/scripts/hit-gate.py).\n",
                               "missing/scripts/hit-gate.py"),
                              (b"See [the reader](../../scripts/hit-gate.py).\n", "docs/scripts/hit-gate.py"),
                              (b"See [the reader](/scripts/hit-gate.py).\n", "/scripts/hit-gate.py"),
                              (b"See `x` and [the reader](../../../scripts/hit-gates.py).\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n[r]: ../../../scripts/hit-gates.py 'The reader'\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n> [r]: ../../../scripts/hit-gates.py\n", "scripts/hit-gates.py"),
                              (b"See [r].\n\n- [r]: hit-gate.py\n", here + "hit-gate.py"),
                              (b"See [the\nreader](hit-gate.py).\n", here + "hit-gate.py"),
                              # A code span in the label leaves the head of the definition as written.
                              (b"See [`r`].\n\n[`r`]: ../../../scripts/hit-gates.py\n", "scripts/hit-gates.py"),
                              # So does a span that runs from the label to the title.
                              (b'See [`r].\n\n[`r]: ../../../scripts/hit-gates.py "`"\n', "scripts/hit-gates.py"),
                              # A definition's destination is every character up to the first blank, and its
                              # path is decoded: an escape, a query and a tail that names a real file hide nothing.
                              (b"Read [r] and then [r].\n\n[r]: missing%2Ers\n", here + "missing.rs"),
                              (b"Read [r].\n\n[r]: missing.py?x=1&y=2\n", here + "missing.py"),
                              (b"Read [r].\n\n[r]: ../../../missing/scripts/hit%2Dgate.py\n",
                               "missing/scripts/hit-gate.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit%2Dgates.py#L1&2 'The reader'\n",
                               "scripts/hit-gates.py"),
                              # The page decodes a character reference and drops a backslash ahead of a
                              # punctuation mark before it resolves the destination, so neither hides the
                              # path, its query or its fragment.
                              (b"Read [r].\n\n[r]: ../../../scripts/hit&#45;gates.py\n", "scripts/hit-gates.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit&#x2D;gates.py\n", "scripts/hit-gates.py"),
                              (b"Read [r].\n\n[r]: missing.py&#63;x=1\n", here + "missing.py"),
                              (b"Read [r].\n\n[r]: missing&period;py\n", here + "missing.py"),
                              (b"Read [r].\n\n[r]: ../../../missing/scripts/hit&#45;gate.py\n",
                               "missing/scripts/hit-gate.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gates.py\\#L10\n", "scripts/hit-gates.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit\\-gates\\.py\n", "scripts/hit-gates.py"),
                              # The backslash a character reference spells escapes nothing and stays in the path.
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gate&#92;.py\n", "scripts/hit-gate\\\\.py"),
                              # The page writes a tab, a line feed and a carriage return that a character
                              # reference spells into the address as a percent escape, so each stays a
                              # character of the path and opens no scheme.
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gate&#9;.py\n", "scripts/hit-gate\\t.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gate&Tab;.py\n", "scripts/hit-gate\\t.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gate&#10;.py\n", "scripts/hit-gate\\n.py"),
                              (b"Read [r].\n\n[r]: ../../../scripts/hit-gate&#13;.py\n", "scripts/hit-gate\\r.py"),
                              (b"Read [r].\n\n[r]: https&#9;://example.com/scripts/hit-gates.py\n",
                               here + "https\\t:/example.com/scripts/hit-gates.py"),
                              # A space and a control character at the head are characters of the first
                              # component, as written too.
                              (b"Read [r].\n\n[r]: &#32;../../../scripts/hit-gate.py\n", "docs/runbooks/scripts/hit-gate.py"),
                              (b"Read [r].\n\n[r]: &#12;../../../scripts/hit-gate.py\n",
                               "docs/runbooks/scripts/hit-gate.py"),
                              (b"Read [r].\n\n[r]: \x01../../../scripts/hit-gate.py\n",
                               "docs/runbooks/scripts/hit-gate.py")):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} links the source files ['{missing}'], which git does not track",
                                cited(text, *actions))
        for text in (b"See [the reader](https://example.com/blob/main/scripts/hit-gates.py).\n",
                     b"See [the reader](//example.com/scripts/hit-gates.py) and [it](mailto:x.py).\n",
                     b"```\necho '[the reader](../../../scripts/hit-gates.py)'\n```\n",
                     b"Write a link as `[the reader](../../../scripts/hit-gates.py)`.\n",
                     b"Write `[r]: ../../../scripts/hit-gates.py` and ``[the reader](hit-gates.py)``.\n",
                     b"See [the cases](../../../scripts/test-readiness.py) and [the guide](../../agents/ci.md).\n",
                     b"See [the reader][r].\n\n[r]: https://example.com/blob/main/scripts/hit-gates.py\n",
                     b"See [the cases][r].\n\n[r]: ../../../scripts/test-readiness.py\n",
                     # Each mark of a destination is decoded once: an escaped `&` opens no character reference,
                     # so the `#` behind it starts the fragment and the path ends in no `.py`.
                     b"Read [r].\n\n[r]: ../../../scripts/hit\\&#45;gates.py\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})
        # A destination on the line after the one that opens its link is one this check does not read, whatever
        # stands ahead of the `]:` that ends the line above. Nor is a line that holds `]:` outside a code span
        # where no definition in the one form the check reads opens it (quote and list markers, at most one
        # ordinal, a label without `]`): the page can end a label there that opens on the line above, holds an
        # escaped bracket or stands behind a marker after an ordinal, and a dead link would then read as text,
        # the tail of its path as a citation of a tracked file or of none. The rule reads the line's form alone,
        # so it holds a sentence with `]:` too.
        for text in (b"See [the reader](\n../../../scripts/hit-gates.py).\n", b"See [r].\n\n[r]:\n  hit-gate.py\n",
                     b"See [r].\n\n\n[r]: <missing%2Ers>\n",
                     # The page reads a definition ahead of the code spans of its line, so a backtick in the
                     # label that pairs with one in the title takes no angle bracket of the destination out of
                     # the line.
                     b'See [a`b].\n\n[a`b]: <../../../scripts/hit-gates.py> "t`"\n',
                     b"See [the\nreader].\n\n[the\nreader]: ../../../scripts/hit-gates.py\n",
                     b"See [a\\]b].\n\n[a\\]b]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. > [r]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. - [r]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. 1. [r]: ../../../scripts/hit-gates.py\n",
                     b"See [r].\n\n1. > [r]: ../../../missing/scripts/hit-gate.py\n",
                     b"Step [2]: run scripts/hit-gate.py.\n",
                     b"See [r].\n\n1. > [r]:\n  ../../../scripts/hit-gates.py\n",
                     b"See [the\nreader].\n\n[the\nreader]:\n  ../../../missing/scripts/hit-gate.py\n",
                     # The page reads a definition ahead of the code spans of its line, so a backtick in the
                     # label that pairs with one in the title or the fragment takes no `]:` out of the line.
                     # A span holds its `]:` as code only behind an opening bracket of its own, and a bracket
                     # behind a backslash opens no label.
                     b'See [`r].\n\n1. > [`r]: ../../../scripts/hit-gates.py "`"\n',
                     b'See [`a\\]b].\n\n[`a\\]b]: ../../../scripts/hit-gates.py "`"\n',
                     b'See [`r].\n\n1. > [`r]: hit-gate.py "`"\n',
                     b'See [the\n`reader].\n\n[the\n`reader]: ../../../scripts/hit-gates.py "`"\n',
                     b"See [`r].\n\n1. > [`r]: ../../../scripts/hit-gates.py#`\n",
                     b'See [the\n`a\\[b].\n\n[the\n`a\\[b]: ../../../scripts/hit-gates.py "`"\n'):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + text.count(bytes([10]))})",
                                cited(text, *actions))
        # A link to a production source cites the file at its destination and asks for that file's anchor.
        for text in (b"See [the reader](../../../scripts/hit-gate.py#L10:20).\n",
                     b"See [the reader][r].\n\n[r]: ../../../scripts/hit-gate.py\n",
                     b"See [the reader][r].\n\n[r]: ../../../scripts/hit%2Dgate.py?x=1&y=2\n",
                     b"See [the reader][r].\n\n[r]: ../../../scripts/hit&#45;gate.py\\#L10\n",
                     # A span that opens behind the label of a definition is code, whatever it holds, and so is
                     # one that opens inside the label behind a bracket of its own: a label holds no unescaped
                     # `[`, so the page reads no definition there and shows the path in the span.
                     b"See [r].\n\n[r]: ../../../scripts/hit-gate.py `x]: <y>`\n",
                     b'See [a`[b].\n\n[a`[b]: <../../../scripts/hit-gate.py> "t`"\n'):
            with self.subTest(text):
                self.refuse(loose(gate_py), cited(text))
                self.assertEqual(self.check(cited(text, one, reader))["runbooks"], {SLUG: "DRAFT"})
        fenced = b"```\nsed -n 1,5p scripts/hit-gate.py > <out>\n```\n"
        self.refuse(loose(gate_py), cited(fenced))
        self.assertEqual(self.check(cited(fenced, one, reader))["runbooks"], {SLUG: "DRAFT"})
        # Only a fenced line is code. The page shows what follows the end of a comment block on its line, so in
        # a text that holds a comment every line keeps to plain text, the fenced ones too. So does every line
        # of a text that holds a run of three backticks or tildes off the first column, in a sentence or inside
        # a fenced block, where the scan's fenced blocks may not be the page's.
        self.refuse(loose(gate_py), cited(b"<pre>\n```\n</pre>\nSee scripts/hit-*gate*.py.\n"))
        for text, line in ((b"```\nls\n```\n<!--\nnote\n--> See scripts/hit-<b>gate</b>.py.\n", 6),
                           (b"<pre>\n```\n</pre>\nSee scripts/hit-<b>gate</b>.py.\n", 4),
                           (b"<!-- note -->\n" + fenced, 3), (b"Run ```ls``` now.\n" + fenced, 3),
                           # In such a text a `<` and a `>` on a later line read as one tag, whatever stands
                           # between them, in a fenced block as elsewhere.
                           (b"<!-- note -->\n```\ncat < in.txt\npython3 scripts/hit-gate.py > out.txt\n```\n", 3),
                           (b"```\nprintf '~~~'; sed -n 1,5p scripts/hit-gate.py > <out>\n```\n", 2)):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + line})", cited(text, *actions))
        # A line that names a source file is read only where the scan pairs its code spans as the page does
        # (`rd.unspanned`). Where a line keeps a backtick outside the spans of its line (a span that wraps, a
        # span behind an escaped backslash or an escaped backtick), the page can show as text what the scan
        # reads as code between two backticks of that line or of a later one in its run of lines: a name that
        # a tag splits, and a link to a file git does not track. A `<` on such a line also leaves no line of
        # the text fenced, since the tag may be live on the page.
        for text, line in ((b"See `foo\nbar` scripts/hit-<b>gate</b>.py `baz`\n", 2),
                           (b"See `foo\nbar\nbaz` scripts/hit-<b>gate</b>.py `qux` and `quux\n", 3),
                           (b"See \\\\`a` scripts/hit-<b>gate</b>.py `b`\n", 1),
                           (b"See \\``a` scripts/hit-<b>gate</b>.py `b`\n", 1),
                           (b"See `foo\nbar` [the reader](../../../scripts/hit-gates.py) `baz`\n", 2),
                           (b"See `foo\nbar` <b>x</b> `baz`\n" + fenced, 4),
                           # A backtick inside a link's destination or a web address opens no span on the
                           # page, which shows the name and the link behind it.
                           (b"See [a](x`y) scripts/hit-<b>gate</b>.py [b](z`w)\n", 1),
                           (b"See [a](x`y) [the reader](../../../scripts/hit-gates.py) [b](z`w)\n", 1),
                           (b"See https://a.example/`b scripts/hit-<b>gate</b>.py `c\n", 1),
                           (b'See [a](x\n"t`") scripts/hit-<b>gate</b>.py `z\n', 2),
                           # A backtick inside the label of a footnote's definition opens no span either.
                           (b"See [^a`b].\n\n[^a`b]: `c` scripts/hit-<b>gate</b>.py `d\n", 3),
                           # The tag that opens a raw HTML block stands ahead of the spans of its run.
                           (b"<div>\nSee `scripts/hit-<b>gate</b>.py`.\n</div>\n", 2),
                           # A line that a fence run leads inside the block ends no paragraph of the page, so
                           # the tag still stands ahead of the spans behind that line, and so does the end of a
                           # comment block that the line stands in.
                           (b"<div>\n~~~\nSee `scripts/hit-<b>gate</b>.py`.\n</div>\n", 3),
                           (b"<!--\n~~~\n--> See `scripts/hit-<b>gate</b>.py`.\n", 3)):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + line})", cited(text, *actions))
        # On a line whose code spans the scan cannot tell, a `<` between two backticks can open a tag on the page,
        # so the tag's own text is read there too: the line the tag opens on is unread with the line that holds
        # the address.
        opened = self.body.count(bytes([10])) + 2
        self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                    f"(line {opened}, {opened + 1})",
                    cited(b'See `foo\nbar `x <a title="` y"\nhref="../../../scripts/hit-gates.py">the reader</a>.\n'))
        # Each `<` that can open a tag is read by itself, so a `<` that opens none hides no tag behind it. The
        # text from a `<` inside a code span, or from one the page shows as text, can run through a quoted
        # stretch to a `>` past the opening of a tag, over a line end or on the one line. The tag behind it
        # is still read by its own text, and the line it opens on is unread.
        for text, line in ((b"Run `cat <in` and that's\nSee <a title=\">\"\n"
                            b"href=\"../../../scripts/hit-gates.py\">the reader\n</a>'>.\n", 2),
                           (b"Run `cat <in` it's <a title='>'\n"
                            b"href=\"../../../scripts/hit-gates.py\">the reader\n</a>.\n", 1),
                           (b"If a <b it's <a title='>'\n"
                            b"href=\"../../../scripts/hit-gates.py\">the reader\n</a>.\n", 1),
                           # A comment opener inside a quoted value of a tag is the value's text, so the
                           # comment behind it, which ends at the same `-->`, is read for itself: the name
                           # it splits over a line end is one the page shows whole.
                           (b'See <a title="<!--">it</a> and scripts/hit-gate.p<!--\n-->y.\n', 1),
                           # A line that a comment and a tag inside it both open on is listed once.
                           (b"<!-- <b\nscripts/hit-gate.py> -->\n", 1)):
            with self.subTest(text):
                self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                            f"(line {self.body.count(bytes([10])) + line})", cited(text))
        # A line that names no source file is not read, so a span that wraps asks for nothing, and a run of
        # lines the scan pairs no span on ends at a blank line and at a fenced block, whose lines stay code.
        self.assertEqual(self.check(cited(b"A span `that\nwraps` names no file.\n"))["runbooks"], {SLUG: "DRAFT"})
        for text in (b"A span `that\nwraps.\n\nSee scripts/hit-gate.py.\n", b"A span `that\n" + fenced):
            with self.subTest(text):
                self.refuse(loose(gate_py), cited(text))
                self.assertEqual(self.check(cited(text, one, reader))["runbooks"], {SLUG: "DRAFT"})
        # Where no line of a text counts as fenced, a line that a fence run leads ends the wrap of a span: three
        # backticks or tildes behind at most three spaces, the backticks with no backtick behind them on the
        # line. The page reads such a line as a fence or, inside a raw HTML block, as text, and pairs none of its
        # backticks with one of another line. A run with a backtick behind it, and a run behind four spaces
        # under a line of text, are text of that paragraph, and a span that wraps runs on through them.
        self.refuse(loose(gate_py), cited(b"<pre>\nA span `that\n~~~\n</pre>\nSee scripts/hit-*gate*.py.\n"))
        for text, line in ((b"```a` b\nc` scripts/hit-<b>gate</b>.py `d` e `f\n", 2),
                           (b"A span `that\n    ```\nwraps` scripts/hit-<b>gate</b>.py `x` y `z\n", 3)):
            with self.subTest(text):
                for actions in ((one,), (one, reader)):
                    self.refuse(f"runbook {SLUG} names a source file on a line this check does not read in full "
                                f"(line {self.body.count(bytes([10])) + line})", cited(text, *actions))
        # The scan models no raw HTML block and no table (`rd.unspanned`). Inside such a block the page pairs no
        # backticks, and it ends a table cell at a pipe inside a span: on these lines it shows whole a name that
        # the scan reads as code a tag splits, and the entry is asked for no anchor. A raw HTML block that a
        # blank line ends holds its tag ahead of each span in it, so only one that runs on over a blank line
        # is read so.
        for text in (b"<pre>\n\nSee `scripts/hit-<b>gate</b>.py`.\n</pre>\n",
                     b"| a | b |\n| --- | --- |\n| x ` y | scripts/hit-<b>gate</b>.py | v ` w |\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})
        # A cited Rust file that the module tree does not place in a build is refused with the reason, whatever
        # the entry anchors: the file may be in a build by a declaration this check does not read.
        for text in (b"See `crates/spdk-sys/native/metadata.rs`.\n", b"See `spdk-sys/native/metadata.rs`.\n"):
            with self.subTest(text):
                self.refuse(f"runbook {SLUG} cites a Rust source this check cannot place in a build: no file above "
                            "crates/spdk-sys/native/metadata.rs declares it, and it is no crate root", cited(text))
        with mock.patch.object(rd.mf, "rust_declarations", side_effect=rd.Refusal("the lister did not run")):
            self.refuse(f"runbook {SLUG} cites a Rust source this check cannot place in a build: its parent module "
                        "crates/kestrike/src/storage/store/mod.rs: the lister did not run",
                        cited(b"See `storage/store/dynamo.rs`.\n"))
        # A tail that more than one production source ends in names no one file, whatever the entry anchors.
        config = {"path": "crates/kestrike-reconciler/src/config.rs", "symbol": "pub fn load", "sha256": None}
        for actions in ((one,), (one, config)):
            self.refuse(f"runbook {SLUG} cites ['src/config.rs'], each of which names more than one production "
                        "source", cited(b"The service file is read in `src/config.rs`.\n", *actions))
        self.assertEqual(self.check(cited(b"The service file is read in `kestrike-reconciler/src/config.rs`.\n", one,
                                          config))["runbooks"], {SLUG: "DRAFT"})
        # Entries of one file hold one list of actions, and the first of them is refused by its name.
        (self.root / RUNBOOK).write_bytes(self.body + b"See scripts/hit-gate.py.\n")
        self.refuse(loose("scripts/hit-gate.py"), entry(), entry("RB-hold-store"))
        # A path the entry anchors, a test file, a file of another kind, a path that names no file, a file name
        # with no directory and a tail no source ends in ask for no anchor.
        for text in (b"The check is `scripts/readiness.py`.\n", b"The cases are in `scripts/test-readiness.py`.\n",
                     b"See `failover/admission_tests.rs` and `docs/agents/ci.md`.\n",
                     b"The fixture is `crates/kestrike/src/bind/fixture.rs`, which its parent gates to tests.\n",
                     b"See `scripts/no-such-file.py`, `hit-gate.py`, `dynamo.rs` and `xscripts/hit-gate.py`.\n",
                     b"See `scripts/hit-gate.pyc`, `scripts/hit-gate.py/x` and `no/xscripts/hit-gate.py`.\n",
                     b"See `scripts/hit-gate.py.bak`, `scripts/hit-gate.py.2` and scripts/hit-gate.py_old.\n",
                     b"See `scripts/hit-gate.py..bak`, `scripts/hit-gate.py.-bak` and scripts/hit-gate.py./x.\n"):
            with self.subTest(text):
                self.assertEqual(self.check(cited(text))["runbooks"], {SLUG: "DRAFT"})

    def test_the_source_inventory_holds_the_files_git_tracks(self):
        # A file outside the revision changes no citation's reading: an untracked source that ends in a cited
        # tail makes no citation ambiguous.
        for cached in (rd.source_files, rd.mf.tracked):
            cached.cache_clear()
            self.addCleanup(cached.cache_clear)
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for path in ("scripts/pkg/tool.py", "crates/x/src/pkg/tool.py", "crates/x/src/lib.rs", "docs/tool.py",
                         "scripts/notes.md"):
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                (root / path).write_text("")
            for args in (("init", "--quiet"), ("add", "scripts", "docs", "crates/x/src/lib.rs")):
                subprocess.run(["git", "-C", temp, *args], capture_output=True, check=True)
            with mock.patch.object(rd.mf, "ROOT", root):
                tracked = {"tool.py": ["docs/tool.py", "scripts/pkg/tool.py"], "lib.rs": ["crates/x/src/lib.rs"]}
                self.assertEqual(rd.source_files(), tracked)
                # The listing is the same under each pathspec mode the caller's environment can set.
                for mode in ("GIT_GLOB_PATHSPECS", "GIT_LITERAL_PATHSPECS", "GIT_ICASE_PATHSPECS"):
                    with self.subTest(mode), mock.patch.dict(os.environ, {mode: "1"}):
                        rd.source_files.cache_clear()
                        rd.mf.tracked.cache_clear()
                        self.assertEqual(rd.source_files(), tracked)
                # A citation names a tracked file by its path from the root, in any spelling of it, or by the
                # tail of a path under `crates/` or `scripts/`; a file git does not track is named by neither.
                self.assertEqual(rd.SOURCE.findall("See .crate/tool.py, ./.crate/tool.py and x.crate/tool.py."),
                                 [".crate/tool.py", ".crate/tool.py", "x.crate/tool.py"])
                self.assertEqual(rd.SOURCE.findall("See -crate/tool.py, ./-crate/tool.py and _crate/tool.py."),
                                 ["-crate/tool.py", "-crate/tool.py", "_crate/tool.py"])
                for cite, named in (("scripts/pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("docs/tool.py", ["docs/tool.py"]),
                                    ("docs/../scripts/./pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("x/src/lib.rs", ["crates/x/src/lib.rs"]),
                                    ("crates/x/src/pkg/tool.py", []), ("src/pkg/tool.py", []),
                                    ("../docs/tool.py", ["docs/tool.py"]), ("scripts/notes.py", []),
                                    ("/opt/checkout/scripts/pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    (".../scripts/pkg/tool.py", ["scripts/pkg/tool.py"]),
                                    ("opt/x/src/lib.rs", []), (".../x/src/lib.rs", ["crates/x/src/lib.rs"]),
                                    (".../lib.rs", []), ("scripts/.../tool.py", ["scripts/pkg/tool.py"]),
                                    ("crates/.../lib.rs", ["crates/x/src/lib.rs"]),
                                    ("crates/.../src/lib.rs", ["crates/x/src/lib.rs"]),
                                    ("docs/.../lib.rs", []), ("crates/.../.../lib.rs", ["crates/x/src/lib.rs"]),
                                    (".../x/.../lib.rs", ["crates/x/src/lib.rs"]), ("crates/.../x/lib.rs", []),
                                    ("x/.../lib.rs", ["crates/x/src/lib.rs"]),
                                    ("opt/checkout/scripts/.../tool.py", ["scripts/pkg/tool.py"]),
                                    ("opt/.../lib.rs", [])):
                    with self.subTest(cite):
                        self.assertTrue((root / "crates/x/src/pkg/tool.py").is_file())
                        self.assertEqual(rd.named_sources(cite), named)
        # A leading `...` leaves out any number of directories, none included: it names the file at the rest of the
        # path from the root together with each file under `crates/` or `scripts/` that ends in it, so a citation
        # that fits two production sources is refused as one that names no one file. Behind it a file name alone
        # names no file, as a file name with no directory does.
        both = ["crates/demo/scripts/readiness.py", "scripts/readiness.py"]
        for listed, cite, named in ((both, ".../scripts/readiness.py", both),
                                    (both[1:], ".../scripts/readiness.py", both[1:]),
                                    (both[:1], ".../scripts/readiness.py", both[:1]),
                                    (both, "scripts/readiness.py", both[1:]),
                                    (both, ".../readiness.py", []), (["readiness.py"], ".../readiness.py", [])):
            with self.subTest(cite=cite, listed=listed), mock.patch.object(
                    rd, "source_files", return_value={"readiness.py": listed}):
                self.assertEqual(rd.named_sources(cite), named)

    def test_a_runbook_item_of_another_kind_and_a_junk_entry_are_refused(self):
        slug = SLUG
        record = edited(lambda r: item(r, "runbook-coverage").update(source=f"runbook:{slug}", kind="simulation"))
        self.refuse("a runbook item is a rehearsal of an index entry", entry(), record=record)
        self.refuse("malformed runbook index: an entry is not", "junk")

    def test_a_package_names_runbooks_the_index_holds(self):
        record, ctx = self.pair(entry())
        package(ctx["gamedays"], "GD-8")["runbooks"] = [SLUG]
        self.assertIn("GD-8", rd.check(record, ctx)["gamedays"])
        self.assertIn("it names no runbook to walk", rd.check(record, ctx)["gamedays"]["GD-11"]["blocked"])
        package(ctx["gamedays"], "GD-11")["runbooks"] = [SLUG]
        self.assertNotIn("it names no runbook to walk", rd.check(record, ctx)["gamedays"]["GD-11"]["blocked"])

    def test_a_committed_runbook_cites_a_source_by_its_symbol_and_never_by_a_line_number(self):
        # Edits above a cited symbol can shift its line number and leave the citation pointing to different code.
        cited = {path.name: re.findall(r"[\w/]+\.rs:\d+(?:-\d+)?", path.read_text(encoding="utf-8"))
                 for path in sorted((ROOT / rd.RUNBOOKS).glob("*.md"))}
        self.assertIn("RB-wave.md", cited)
        self.assertEqual({name: lines for name, lines in cited.items() if lines}, {})

    def test_a_runbook_item_cites_an_index_entry(self):
        slug = SLUG
        record = edited(lambda r: item(r, "runbook-coverage").update(source=f"runbook:{slug}"))
        report = self.check(entry(), record=record)
        self.assertIn("runbook-coverage", report["domains"]["runbooks-and-training"])
        # A source names where the item's grade is read: the DRAFT entry is listed under its gate, and the item,
        # which names a source, is no gap.
        self.assertNotIn("runbook-coverage", report["gaps"])
        self.assertIn(f"runbook {slug} is DRAFT", report["open"]["runbooks"])

    def test_a_delegated_class_holds_a_floor_item_of_a_kind_outside_the_acceptance_record(self):
        rehearsed_safety = {**item(RECORD, "host-loss-safety"), "id": "host-loss-safety-rehearsal",
                            "kind": "rehearsal", "source": f"runbook:{SLUG}"}
        record = edited(lambda r: r["classes"]["host-loss"]["excluded"].pop("rehearsal"),
                        lambda r: r["items"].append(dict(rehearsed_safety)))
        self.assertIn("host-loss-safety-rehearsal", self.check(entry(), record=record)["floors"]["safety"])

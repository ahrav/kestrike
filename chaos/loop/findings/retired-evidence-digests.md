# Finding: `run.json` and `sweep-status.json` of the fifteen retired runs do not hash to the digests their receipts record

Runs of record made by the Python harness before the import of 26 November 2026: the
twelve pairs retired on 12 December 2026 and the three pairs of `ks-escape-2075` retired
on 13 December 2026 (`chaos/loop/stops/scenario-rows-1210.md`,
`chaos/loop/stops/escape-pairs-1210.md`). Owner: the lead of cells-start-scan-parses. Status: closed on
14 December 2026, when the owner stated why the bytes differ ("The cause" below). A
review of the remake's commit found the difference, and the helper session of cells-start-scan-parses
that made the runs again reproduced it. The answer of the owner's delegate of
13 December 2026 at 04:50 UTC, recorded outside the repository, asks for this finding
and says that the retirement of the pairs does not close it.

```text
Class:     harness result
Property:  docs/agents/chaos.md, "When the receipts of record are made again": "A receipt binds
           its verdict to the build digests of the judges' and the harness's libraries, to the
           SHA-256 of each evidence file, and to the digests of its row and its scenario row
           without their statuses." A receipt lists those digests under key.evidence, one for
           each of the run's five evidence files.
Trigger:   The import of the repository, bf21339884be, rewrote two kinds of bytes in the
           evidence files and no digest in the receipts ("The cause" below). No step of a session
           after the import is known to have changed a file or a receipt.
Effect:    In each of the 34 receipts of the fifteen runs, the digest recorded for run.json and
           the digest recorded for sweep-status.json differ from the SHA-256 of the file the tree
           held beside it, and the digests recorded for findings.json, history.jsonl and
           suspects.jsonl equal their files'. So the recorded verdicts of the fifteen runs are not
           bound to the run.json and the sweep-status.json that the tree held: 30 files, two for
           each run. The contract check did not print the difference while row-changed-after-run
           stood for each run. The verdict table of the remake compares each retired receipt's
           recorded verdict with its replacement's, so it rests on those recorded verdicts and
           not on a judgement of these 30 files. Data at risk: none of the cache. The twelve runs
           made again on 12 December 2026 are no part of this finding: each of their evidence
           files hashes to the digest its receipts record.
Evidence:  The import bf21339884befe4f6659db1b8ae466fede5e042d and main
           d05a6694032da241f4e1bc9c7f2b60374734ea69 hold the bytes: chaos/runs, with its 75
           evidence files, and chaos/receipts, with the 34 receipts, are each the same tree
           object at both, and at 7592e8ab22ec6810fe3fce64e2ad1d23224842c1, from which the tools
           crate's cases read the retired evidence. Read once on an aarch64 Linux worker from the
           objects of each of the three commits: the SHA-256 of each evidence file's blob against
           key.evidence of each receipt of its run, 170 comparisons at each commit, 102 equal and
           68 different, the same at all three. The receipts of one run record the same digest
           for a file. The table below gives both digests for each of the 30 files.
Unknown:   Whether the files the judges read on the day of each run were the bytes the recorded
           digests hash: that rests on the receipt's form, a digest of each evidence file the
           judge read, and no record of the runs' day shows it. Which step of the import made
           the two rewrites.
```

The class is a harness result: the finding is about the record of the runs, and it
shows no behavior of the cache. It stayed open until the owner of this finding stated
why the bytes differ, and it closed on 14 December 2026 with "The cause" below. The
finding as opened, with the cause unknown, stands at `main`
`7f901c208b3e67ff15b8c29eb15bc25b3a170441`. The fifteen pairs have left the tree and
stand at the commits above.

| Run | File | SHA-256 the receipts record | SHA-256 of the file |
| --- | --- | --- | --- |
| `upload-live` | `run.json` | `551968ce6de60900e0feae49ce0a1c4e867bafd26bbed63fed2ee4877f2f0f05` | `43a403a03751fce0d20cfaf32804dd3f31f02e541d6a6f4067eb9420ab526ac7` |
| `upload-live` | `sweep-status.json` | `aa0b57dc3aec2f586b68610a2f2df1865b9120609e198dc807bdb55733607b08` | `94f5a74a5a7314e0362ab9cdfc554be9c41fe4f8a10665e6504e9278a1f132c9` |
| `upload-corrupted` | `run.json` | `0ccfde26d4b6f82dfdd1a70065cfab12e3cbe78cb00fd2a3be884f55e6ab8bbe` | `cbb2abb027b54f6367f646568a4c5a69d7d1e397312f13516854ae14b55d746a` |
| `upload-corrupted` | `sweep-status.json` | `6e0eeebb194e952d153f6201ddbaca10ab46d8974bb97290f58bdd22cf8bae02` | `4a44ec6ef784e9ab38cd92e8d15822c29b5756ab771ef541e695cb5f62943bc4` |
| `cluster-live` | `run.json` | `475a9a3f3dc790de98d4f71de48e01b2d5622c126935738115f81f9f6e0c819f` | `55f6527f19433203cdb9b2887651248eb73ccf607958e3c4f447d122c59943e8` |
| `cluster-live` | `sweep-status.json` | `30472bf0e03781115fd1afcfc08953b67be7c6017896a6b203a5eeeb9fc7226a` | `02823f3ca8755ff40a62c807dc495b2dc1764301780966eee45d2bf15c2f0ba6` |
| `cluster-stale-read` | `run.json` | `bdfb13ea824cdffee1d470b26f1a2d7c41df7a9bf237c19c609f35bd83494ffa` | `a78fd4230375fe3327ddad638e4e0dd25ea845453bf459ff9ea0aa6ed7d29443` |
| `cluster-stale-read` | `sweep-status.json` | `ffce08773b779fbeab15c023be5fb7b629ec81be01f95012c91d834ae3cdb1eb` | `b31f69d80373794b60e642542a88e8b93c4c4cd3b57830c57b19be37570122c7` |
| `record-upload-1-1125b` | `run.json` | `cc4870138d712dcef98a6778454c6755c1c362d1c03b0ced6b1d25da54e2ecf3` | `78fd4d38f8a8689ad3fd61d60fefaf152101212068f78e5e9fe51f74fb22f4fb` |
| `record-upload-1-1125b` | `sweep-status.json` | `7f8f579a8c7997fdf94757e2d3b83d9dc802f52b49e3706c77851f03195fcf8d` | `d23c253e0aa516367a2136786abe760b7460e54c0c442bbc3894f9b40ba887c3` |
| `record-upload-2-1125b` | `run.json` | `a03a838e1ff249e4d0fee5301fa20e8a4dc78e0633435d6b62e5d973c381c33f` | `a6498b599a0b6b2d43cf0d1ffc63c18e6e67889617b5202ac6921ab78e6bec3e` |
| `record-upload-2-1125b` | `sweep-status.json` | `3714a5c5f4613d7f6ef41bc8865472edf540a60a0e633d93071b12259e94f4d8` | `8e7f90e2045a191890d168678513e1267c4cbc8ae1f83ca7d2e25076d07d5d73` |
| `record-cluster-1-1125b` | `run.json` | `613bf9a260983e3d37293b944db511d20779ef030a0d532d12326ec9fb2137cc` | `b44bb5cca4f3cf7026fd8293d05438af855f62163f0c32baa6d433492c2a4137` |
| `record-cluster-1-1125b` | `sweep-status.json` | `317791a92214917aeed8d2a24c64c395838ef45e0fbebffe7c68bc41efa2ae20` | `d7508d3a1341b5ec5283230cf7c0ff641891ea2f16c892a60eb3ab55bdcb8b5d` |
| `record-cluster-2-1125b` | `run.json` | `cc665b4243e8c35de00dfa923117e92aecd385512be42dc321cdc85482d2f6af` | `34d336d9d115601d30b4630a61e0830c64e781724dd103de4c7ea5961e8d3af1` |
| `record-cluster-2-1125b` | `sweep-status.json` | `e34ac5edff348e2e4795a3bb38fb8b666ed3a8db1a49ce3ca791a1e3fcd5f7c7` | `c75df8b37bb953d63435e5c6487c13a2c371b05815073b8e18dea0f14feb933a` |
| `record-escape-live-1125b` | `run.json` | `de3c50f9d3e2246d50210cab1fda31a790fadc4f1deb64a63bf51ed5c64710c2` | `a16f865dea35e35f07a45857c6819061d01ff4db7305a70b349322c707bca59b` |
| `record-escape-live-1125b` | `sweep-status.json` | `a9b5581b2678b640e70812c2ba9b16a516bb49e06e9e2bb526a8fb32caa3564b` | `98e815ebe884e39e633ee07c967c0482e40426d15418e0d96b3533171f869079` |
| `record-escape-judged-open-1125b` | `run.json` | `ecf35d94b02934e66cd185961e8e1b47989b14a3f5e1f0a0262e1cd6fbd981ab` | `6e71d2721dc018afa6d8635697481fb8921cee7dea3035910b6fd5c245ebbfe3` |
| `record-escape-judged-open-1125b` | `sweep-status.json` | `5534971f27b38900689bf4196059860ad6accfdec83c728f6f7119ffe71741d7` | `187cdccb6d042a57fd4a572a399d85c0852a6c76a556078480e3fd51f39d8426` |
| `record-loop-1-1125b` | `run.json` | `ed491aeea9fd2db46f41c4ebb4ea52facdeca4e89b5bb90d70d48c1058933f7a` | `d95f63c4aef7c72a3477d37ef07515e26742b9f72a96583b212a02340828ccdf` |
| `record-loop-1-1125b` | `sweep-status.json` | `18e06e81a8d130feabf08c00a553d2ae5f4571b269b9add2dbe24f8b75320626` | `11e8fee9d0d5143608639aa949556853659dc6de2561e718869d0ac3707b6f64` |
| `reach-live-1125b` | `run.json` | `d4169b1c4b2dbf0c66ee9e2bab972db03475a0d953fc0acdc1d63e6cfce5888c` | `35f562b338735e00bec0a984b7d83278b9a7962d29a7dfd2d8151fea99177720` |
| `reach-live-1125b` | `sweep-status.json` | `4b10dbd93b1f05c179cd9b6d36042541aec59c44a1af6bd5dfb8793f2a9747b2` | `137a76235b0d7575171aeca4e4cb83ccc2d91b92a8340ddc693dc7a23d87780a` |
| `reach-control-1125b` | `run.json` | `1e2554ff825b5c779d54029417c2d9c359e28dcc0cb6b8848ebf32e5d8b9e365` | `f81387d9a3361cc7ed3160e16de85a9ffaaffb889a631cff98286c854946b50c` |
| `reach-control-1125b` | `sweep-status.json` | `563a959f0e5d490770e30ec2185f802ebdd62c6e923c4d4d7cd0bb92136ec5e8` | `317f840c6d5823524f12330daf4e5a26651e9db594eb92a4fcf24b7e651fa2d7` |
| `ordering-live-1125b` | `run.json` | `4cedcafd1cd0bd9c197dce940727f5ca445ba5d9635e6b48bd854e3c3279f066` | `8080065378811fad40c679a37a330a01a4e3382f9d7706f7abfbdbff2671f08a` |
| `ordering-live-1125b` | `sweep-status.json` | `bd4bf757c0ba11a14be23546a8b649147464f8dd7f338546e016849e6e2fd60c` | `8edddfb6ad84ea0afaa6e74eb8b2bddae10f0110c213113683461794878b8ca8` |
| `ordering-premise-unmet-1125b` | `run.json` | `7cf97d567aa99efc52334ef644357fef15fc6df7510473d030dda95898ca1858` | `398fd7b5c455ae79974a920efabfefb50e8b67c4b85e5fae62d75ae789aba37b` |
| `ordering-premise-unmet-1125b` | `sweep-status.json` | `ecbc7b20a82f012520cafcaf9e67f4951b0893b63369b1e2615564931eaf4e3b` | `d40bc6be0d5fbf85a246dbf2daa23669e47b5c42f6eb7c492ed8e9dc8f70e210` |

## The cause

The owner of this finding, the lead of cells-start-scan-parses, states the cause by this
change. The lead's task of 14 December 2026, recorded outside the repository, which the
session of cells-start-scan-parses that wrote this section read at 18:12 UTC, gives the
cause and the counts below and asks that this change state them as the owner's; the same
session measured them that day for its plan, which the lead's answer of 18:03 UTC took
up. The import of the repository, `bf21339884be`, rewrote two kinds of
bytes in the evidence files of the fifteen runs and no digest in their receipts:

- In each `run.json`, the prefix `ic-` of the `scenario` value became `ks-`, as for
  every scenario and invariant the import renamed (`chaos/loop/log.md`, the entry of
  2026-12-14T00:05Z). One line of each of the 15 files.
- In each `sweep-status.json`, the number each `known` row carries, which the import
  rewrote from the earlier tracker's to this repository's. One row of each of the four
  runs `upload-live`, `upload-corrupted`, `cluster-live` and `cluster-stale-read`, and
  seven rows of each of the eleven runs whose ids end in `-1125b`.

So the bytes with both rewrites undone are the bytes each recorded digest names. Each
committed `run.json` and `sweep-status.json` differs from them in the lines above alone,
and the other three evidence files of each run equal their recorded digests as
committed. On the receipt's form, a digest of each evidence file the judge read, the
undone bytes are the files the harness wrote and the judges read before the import; no
record of the runs' day shows it otherwise ("Unknown" above).

The method. Read once on an aarch64 Linux worker on 14 December 2026, from the objects
of `main` `d05a6694032da241f4e1bc9c7f2b60374734ea69`, the commit named under Evidence.
Each evidence file's blob was copied outside the repository, and both rewrites were
undone in the copy: `"ks-` back to `"ic-` in `run.json`, and in `sweep-status.json`
each `known` row's number back to the earlier tracker's. That earlier number stands in
the title of the merge whose diff removes the row of the same pin from `KNOWN` in
`crates/campaign-supervisor/src/campaign/known.rs`, the fix that flipped the pin to a
pass: it is the number right after `fix-` in the branch name the title gives. The merge
of the two `lw` pins gives two numbers there, the first for
`lw1-waiter-submit-refused-twice` and the second for `lw2-waiter-receive-finds-no-buffer`.
The six merges hold the seven pins:

| Merge | Pin |
| --- | --- |
| `b02472a5c72b7f3aef23ea4a7927266543180805` | `k9-placement-across-close` |
| `3e70ef5313a3571510738a3cb654586615effc32` | `ss2-peer-read-waits-for-one-command` |
| `84c66253f46bf194ad74798b35194c3ecd63f959` | `wl1-closed-pass-lost` |
| `f2c856e6ed515c36167f68a18eb0d2d142adce47` | `wl2-fill-in-pass-lost` |
| `d6d51159607fe9d07e38bbb652c042e361d08e69` | `rs1-wide-unit-roots-lost` |
| `9fd379dac8c8c094bebb2346b07b6dbb6f4de061` | `lw1-waiter-submit-refused-twice` and `lw2-waiter-receive-finds-no-buffer` |

Each undo changes the lines named above and no other line. The SHA-256 of each copy
was then compared with `key.evidence` of each receipt of its run.

The counts. Of the 170 comparisons under Evidence, 102 equal as committed, and all 170
equal after the undo, so each of the 68 differences closes. The 30 files of the table
above change under the undo, and the other 45 evidence files are the same bytes. The
same `run.json` rewrite reaches the fixture runs under `chaos/tests/`, read once on
14 December 2026 from the files of `main` `7f901c208b3e67ff15b8c29eb15bc25b3a170441`.
Seven of the twelve fixture runs have receipts there: 16 of the 72 evidence digests
those receipts record under `key.evidence` are of `run.json` and equal the file only
after the same undo, and the other 56 equal their files as committed. The other five,
the four ordering runs and `fixture-reach-live`, have no receipt there, so no recorded
digest shows the bytes their files held before the import. Their `sweep-status.json`
files carry `known` rows numbered as the retired runs' rows are after the import, one
in each ordering run and seven in `fixture-reach-live`, which the campaign binary of
`reach-live-1125b` swept.

## The twelve pairs retired on 13 December 2026: their evidence digests

The twelve runs whose ids end in `-1212b` were made on 12 December 2026 and left the tree
on 13 December 2026, in the commit that adds their replacements, whose ids end in `-1213c`
(`chaos/loop/stops/app-identity-1212.md`, "The third make of the twelve runs, on
13 December 2026, behind the probe change"). They are no part of the finding above: each of their evidence files hashes to
the digest its receipts record. The answer of the owner's delegate of 13 December 2026 at
12:24 UTC, recorded outside the repository, asks that the retired runs' evidence digests
stand in this file and that the record name the commit that keeps the retired pairs.

`main` `922513786508d579d6cd3d1a837666e092fc028b` keeps the twelve pairs: `chaos/runs`
there is the tree object `4e8ccc1d1d018194846a9f3c14952bc810be59d2`, with the 60 evidence
files, and the twelve receipt directories under `chaos/receipts` hold the 28 receipts. The
first parent of the commit that removes the pairs holds the same twelve run directories and
the same twelve receipt directories.

Read once on an aarch64 Linux worker on 13 December 2026, on the files of that commit: the
28 receipts record 140 digests of the 60 evidence files under `key.evidence`, and each
equals the SHA-256 of its file. The receipts of one run record the same digest for a file,
so the table gives one digest for each file. The receipts read `stale-receipt` at that
commit because the build digests of the judges' library and of the harness's library
changed with the probe's source, and for no difference in the evidence.

| Run | File | SHA-256 of the file, equal to the digest its receipts record |
| --- | --- | --- |
| `upload-live-1212b` | `run.json` | `1e127365afdb9522d6662d11d513dd9a0403b4f6a97f8ed06470002da8f83419` |
| `upload-live-1212b` | `sweep-status.json` | `c72e70b863863dc03442ceb79b27a3e0565b9be9017c7843a9ba23f2c5e598ee` |
| `upload-live-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `upload-live-1212b` | `history.jsonl` | `6fcf9a986cc98f830693fce484026733368533008931c79071766fa4674970a6` |
| `upload-live-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `upload-corrupted-1212b` | `run.json` | `04dfcb9c7da19e09f665f09bdfecf915789ab09c9150299535ae286b7ff5da38` |
| `upload-corrupted-1212b` | `sweep-status.json` | `d613106095e793b3a3705d8c6a32b1ec03df49891a4a9c3ae6bceb237e45eb05` |
| `upload-corrupted-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `upload-corrupted-1212b` | `history.jsonl` | `0a0ab8d977ea51b3857362797823ef21198c300f25d58af076629f86e44169d7` |
| `upload-corrupted-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `cluster-live-1212b` | `run.json` | `7da584846956aeece9e8c84811bcaa96196b22fb1d1dd0c6937c3383d1488196` |
| `cluster-live-1212b` | `sweep-status.json` | `6ebdb8ee42fc65cb5e9e08d4683f215e63cb4bd15037e2d2992b95b165f22349` |
| `cluster-live-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `cluster-live-1212b` | `history.jsonl` | `e655e182fdfc08815271cb8768985beaa531bc8801adafd189b570a066e488de` |
| `cluster-live-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `cluster-stale-read-1212b` | `run.json` | `89dfba886aca9a61103344d7ccf14c8347d65b13dccea2afe270b76e2cefcfbc` |
| `cluster-stale-read-1212b` | `sweep-status.json` | `a84c04034e4ea70c196cceb65046a5e40161ae5952cb88b31512bd343769372e` |
| `cluster-stale-read-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `cluster-stale-read-1212b` | `history.jsonl` | `4e95deb13df2056c30028d36495708d300055671f470c386229808c24d7f65e8` |
| `cluster-stale-read-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `record-upload-1-1212b` | `run.json` | `9876c5f945ba1a43ca57d16d8fca96f1608689dabf3a3202c62bbba6d1f58adb` |
| `record-upload-1-1212b` | `sweep-status.json` | `8c9cc7ee8d8154238563f55fd25e13cbd3488b0fdd39cc95648e464aa54e9b70` |
| `record-upload-1-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `record-upload-1-1212b` | `history.jsonl` | `2d2deefa37c0891a7ffc8e1ed206ad135fa508e808d91eabe62932cfa5067193` |
| `record-upload-1-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `record-upload-2-1212b` | `run.json` | `0be9a89d702a34e37a6071d78b26ec7f4d26b0738826e591125430666b14c92e` |
| `record-upload-2-1212b` | `sweep-status.json` | `7b734c1f2f6e0bd3ce928acba5c2a01fc9b0c692f53bb4a14a450e4595e07327` |
| `record-upload-2-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `record-upload-2-1212b` | `history.jsonl` | `90155bc023a2804c9cacca79197bd8e060d7e2657f67d57e9d8d9ddbb1a44e77` |
| `record-upload-2-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `record-cluster-1-1212b` | `run.json` | `bae0fdd492e3a34a04f7ccc6f8948e32b4415d733bcaddc1747080dfb4664b02` |
| `record-cluster-1-1212b` | `sweep-status.json` | `fe5e8f355a5faa447b757fd2f8114e58ec651145317b93a6a3383594aa79bb50` |
| `record-cluster-1-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `record-cluster-1-1212b` | `history.jsonl` | `082161f3e64a6c91607d1d98d078c6d6fb27fd4bd07bacd2fabf6c6789a38e31` |
| `record-cluster-1-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `record-cluster-2-1212b` | `run.json` | `fd0c9c507952999466b26c29aeff16aa0639e38d5b5cd00dc8159517db9c9ea5` |
| `record-cluster-2-1212b` | `sweep-status.json` | `c20007462611988408afe21fa721e26fa72310f2fcb596e75a9b4f7d868ab7cc` |
| `record-cluster-2-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `record-cluster-2-1212b` | `history.jsonl` | `0afdba75f34bd439a26cc9106a37491952d6338d6e26a4ac711ed80233b24833` |
| `record-cluster-2-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `reach-live-1212b` | `run.json` | `3fc4bf042e1f899f8af691f2093592f4b22ad0b2acd10b169975ec334a547f82` |
| `reach-live-1212b` | `sweep-status.json` | `3b6dd7026b08fb3f541559a220f20b17865782e72a97d471a031ed0c035b2adb` |
| `reach-live-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `reach-live-1212b` | `history.jsonl` | `06e69cb64919ddc526b9c8529686628556430cbad6e50041412de1c2fbfce005` |
| `reach-live-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `reach-control-1212b` | `run.json` | `2b68d7661a2cd3ba5b844fdef234efac28e50d3328b9b03365a979eade9c9e97` |
| `reach-control-1212b` | `sweep-status.json` | `97c4fe9b7be7220cebcb6ccbc6fe6d64500e59a618e4804978e97429a8a7f95d` |
| `reach-control-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `reach-control-1212b` | `history.jsonl` | `c1770818a5e089dbc1eceb3fe75cd92f63c81f49d1f8e7aef48b823f47de6205` |
| `reach-control-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `ordering-live-1212b` | `run.json` | `d47dea562aa8bc8691e3f6a1f0f0454d8e15f1de8ada682daee9995f76da77e1` |
| `ordering-live-1212b` | `sweep-status.json` | `a98aca6c12b53a15ee77fcf7deb680529b7005397f74b94e0884d6cfcb73c089` |
| `ordering-live-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `ordering-live-1212b` | `history.jsonl` | `0b37eb5d990a67db162ce8c0bce181a196e83524f5027c0a952daefb7264a267` |
| `ordering-live-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |
| `ordering-premise-unmet-1212b` | `run.json` | `619777251ac03f4afcb4a26217841ae6763aa72f6023d3ec7e800310391ab6a0` |
| `ordering-premise-unmet-1212b` | `sweep-status.json` | `40da691b68a7679ce2bd2e1b2695b4a2f64f2c01f8402d84620e3c2c71e78271` |
| `ordering-premise-unmet-1212b` | `findings.json` | `b1ad033a239efa75bd330685f46f03117f82992da1169eefe7a84f59e1c50f8d` |
| `ordering-premise-unmet-1212b` | `history.jsonl` | `af32a99b2746863575b5376db1a09bcaad1c51b785c8f1694f41a4b2703aade7` |
| `ordering-premise-unmet-1212b` | `suspects.jsonl` | `e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855` |

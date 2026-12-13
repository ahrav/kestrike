# Finding: `run.json` and `sweep-status.json` of the fifteen retired runs do not hash to the digests their receipts record

Runs of record made by the Python harness before the import of 26 November 2026: the
twelve pairs retired on 12 December 2026 and the three pairs of `ks-escape-2075` retired
on 13 December 2026 (`chaos/loop/stops/scenario-rows-1210.md`,
`chaos/loop/stops/escape-pairs-1210.md`). Owner: the lead of #1613. Status: open. A
review of the remake's commit found the difference, and the helper session of #1613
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
Trigger:   None known. No step of a session is known to have changed a file or a receipt. The
           difference is read from the committed bytes alone, at each commit named under
           Evidence.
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
Unknown:   Why the bytes differ. Which of the two changed, the file or the digest in the receipt,
           and when. Whether the files the judges read on the day of each run were these bytes.
           Whether the bytes differed before the import: it is the first commit of this
           repository, and its history holds no earlier copy of either.
```

The class is a harness result: the finding is about the record of the runs, and it
shows no behavior of the cache. It stays open until the owner of this finding states
why the bytes differ, or the owner of the repository accepts the difference as
unexplained. The fifteen pairs have left the tree and stand at the commits above.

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

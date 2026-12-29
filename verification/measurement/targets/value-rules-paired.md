# Value rules for the rows of `ebs` judged beside the start commit

This file stands beside `value-rules.md` of this directory, which holds the sections named below and every other rule of these rows.

Five rows of `ebs` hold a member `paired` in the targets file, and this file decides their state at a head: `hit-latency-p90`, `hit-latency-p99`, `hit-latency-large-p99`, `hit-throughput` and `first-recovered-hit`. In a later boot of the cell's host the start commit itself read past the edge of two of these rows, for a cause that no reading shows. So on these rows a sealed edge does not tell a change of the cache from a move of the cell, and each is read against the start commit in the same boot. For the five this file stands in place of the comparison with the sealed value that the sections "The value of a row" and "Whose change a row on `ebs` measures at the final head" state. The five other rows of `ebs`, and every row of another kind, are judged against their sealed values.

- **The runs.** Five runs of the candidate (K) and five of the start commit (S) stand on one cell in one boot of its host, with one workload file for both, which names every measuring program by digest. The first of them starts 14 hours (50,400 seconds) or more behind the start of the boot. Each arm holds one run at each of the seeds 1 to 5. The start runs are of the class `instrument` and name the seal that the candidate's runs name.
- **The order.** It is written ahead of the first run: S K K S S K K S S K. Each seed is one block of S and K, and every second block is mirrored. Where the release test executable of the candidate's build (T) is measured beside its binary (K), a block holds S, K and T, and every second block is mirrored: S K T, T K S, S K T, T K S, S K T. K and T are never pooled, and each is held against the same five start runs.
- **A void run.** Whether a run is void is decided ahead of a read of its values. A void run is taken again in its place with its seed. No run is added behind a reading.
- **The state.** The gap is the difference of the candidate's median of five and the start commit's median of five, above 0 where the candidate is the worse. The row reads `met` where the gap is `floor` or less, exactly at `floor` included, and `missed` where it is more. `floor` is the row's sealed F, and `edge` is the row's absolute edge, the sealed value with F inside it:

| Row | Unit | `floor` | `edge` |
|---|---|---|---|
| `hit-latency-p90` | ms | 0.012 | 5.278 |
| `hit-latency-p99` | ms | 0.0415 | 5.8605 |
| `hit-latency-large-p99` | ms | 0.067 | 6.492 |
| `hit-throughput` | bytes/s | 101000 | 176701000 |
| `first-recovered-hit` | s | 0.0318 | 1.5412 |

- **A start commit that moves inside the series.** Where the median of the start commit's first three runs and the median of its last three part by more than `floor`, a `met` reads `undecided`, and a `missed` stays `missed`.
- **`own_floor`.** It states how far apart this form reads one commit from itself on the row: ten runs of the start commit stand in one boot, 14 hours or more behind its start, in the order S K K S S K K S S K. It is measured on this series of two arms, also where T stands as a third arm in the series that is judged. The row names the five in the place of S under `start` and the five in the place of K under `again`. Inside each seed's pair the two runs can be swapped, which gives 32 ways to make the two arms. `own_floor` is the largest difference of the two arms' medians over the 32, unrounded. It says how small a difference the form can tell, and it widens nothing. It is under 1.5 times `floor` on every row, and it never widens `floor`.
- **No verdict.** The row reads `no verdict` where the start runs are missing or fewer than five, ran in another boot, on another machine or with another workload file than the candidate's, started less than 14 hours behind the start of the boot, or stand out of the written order.
- **What stands beside the state.** The word of `edge` for the same five runs of the candidate is printed beside the state, `missed` where it is missed. No report says that all ten rows are met without saying that five were judged in this way and what their absolute edges read.

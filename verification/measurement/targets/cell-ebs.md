# The `ebs` cell and the words of its record

`targets-ebs.json` cites fifteen runs, and `verdict-ebs.md` counts five more. `runs-ebs.jsonl` holds one row for each of the twenty. This file states the cell the runs ran on, each fact with its source, and the meaning of each word that the targets file and a run's row use.

The case `targets_record::the_committed_record_recomputes_the_sealed_rows_and_the_verdict` of the tools crate, under `crates/kestrike-tools/tests/targets_record/`, reads the four files and `value-rules.md`. It holds each fact below whose source is a run's record to every row of `runs-ebs.jsonl`, it holds that file to the row count and the digest this file states, and it fails where this file leaves out the name of a member of a targets row, of a run's row or of a result, or one of the words `record`, `path`, `anchor`, `blob`, `series`, `cache`, `device` and `both`.

## The cell

| Fact | Value | Source |
|---|---|---|
| Instance type | `r8gb.24xlarge` | each run's record, `host.host_class` |
| Processors | `96` | each run's record, `host.host_cpus` |
| Architecture | `aarch64` | each run's record, `host.arch` |
| Page size in bytes | `4096` | each run's record, `host.page_size` |
| Kernel | `6.12.115-140.213.amzn2023.aarch64` | each run's record, `host.kernel` |
| Volume type | io2 | the cell's probe record at the runs' time, `volume_type` |
| Volume size | 536,870,912,000 bytes (500 GiB) | the cell's probe record, `device.size` |
| Transport and model | NVMe, "Amazon Elastic Block Store" | the cell's probe record, `device.tran` and `device.model` |
| Provisioned operations | unrecorded for this cell | no provisioning record of the cell's volume is kept; the other `ebs` cells of the same class in the same measurement work were provisioned at 16,000 operations a second |
| Provisioned throughput | unrecorded | no record is kept |

What the table rests on:

- A source that reads "each run's record" names a member that the run's row of `runs-ebs.jsonl` holds under `host`. The case compares the value with that member of all twenty rows, and it fails where a row's `host` holds a member this table does not state.
- The cell's probe record stays outside this repository. A fact with that source, and a fact that reads "unrecorded", is checked by no case.
- A row holds no member that tells one host or one volume from another of the same class, so the rows do not show which runs shared a host or a volume.

## Words of the targets file

A row of `targets-ebs.json` holds ten members. `measure`, `unit`, `direction`, `value`, `noise_floor`, `runs` and `rule` carry the terms of `value-rules.md`. The three others:

- `id`: the target's name, the kind and the measure joined by a dot, as `ebs.hit-latency-p50`. A run's row names the same target under `target`.
- `controlled_by`: which part of the measured path the row's figure answers to. `cache` means the cache's own code decides it, `device` means the volume decides it, and `both` means both do. It tells a reader whether a change of the cache's code can move the row.
- `evidence`: the pointers to what the row's value and noise floor were computed from. A pointer has one of two forms.
  - A run pointer holds `record` and `id`. `record` names the record of runs the pointer leads into, `runs.jsonl`, which stays outside this repository. `runs-ebs.jsonl` holds that record's rows for the runs the ten targets cite, and for the runs a verdict counts, without the members that name a host, a path, a boot, an image, a volume or a custody list. `id` is the run's id, the member `run` of its row.
  - A file pointer holds `path`, `anchor` and `blob`. `path` is a file of this repository, `anchor` is the heading of the cited section, and `blob` is the git blob id of the file's bytes the row was computed under, which `git hash-object` prints for the file.

## The parts of a run id

A run id holds four parts joined by hyphens, as `noise-ebs-2-e1`.

1. The class word: `series` for a run of class `baseline`, `noise` for class `noise`, and `candidate` for class `candidate`.
2. The kind, `ebs`.
3. The series the run was ordered in. `series-ebs-2` is the kind's second series of baseline runs, and `noise-ebs-2` holds the noise runs of that series. `H` in `candidate-ebs-H` names by a letter the candidate head that was judged, `7f901c208b3e`.
4. The run's slot in its series. In a noise id a letter stands ahead of the number: `e` and `f` are the two builds of the start commit, each built once, and the number is the seed, 1 to 5. The five rows of one letter hold one `binary_sha256`.

## Members of a row of `runs-ebs.jsonl`

`runs-ebs.jsonl` holds 20 rows, one JSON object a line, and the SHA-256 of its bytes is `571ea5b379ced20cd0d6c031df1663df03315802f9cdf5d0cfb06fca6340fbe8`. The case recomputes both figures, so a change of any byte of that file fails the case until this line states the new digest.

Each row holds these members:

- `run`: the run's id.
- `class`: `baseline`, `noise` or `candidate`, the classes of `value-rules.md`.
- `kind`: the device kind, `ebs`.
- `commit`: the commit whose source the run's executable was built from.
- `seal` and `seal_sha256`: the seal the run stands under, by its name and its SHA-256.
- `state`: `complete` for a run that ran to its end and printed a line for every target. Every row of the file reads `complete`.
- `started` and `ended`: the run's start and end, in seconds of Unix time.
- `binary_sha256`: the SHA-256 of the measure executable the run ran.
- `lock_sha256`: the SHA-256 of the `Cargo.lock` the executable was built under.
- `toolchain`: the version line of the compiler that built the executable.
- `host`: the members of the cell's host that the table above states.
- `results`: one entry for each target, with the `target`, the `value`, the `low` and the `high` of the line that `measure-judge` printed for it.
- `record_sha256`: the SHA-256 of the text of the run's original record. That text stays outside this repository with the members that were cut, so the digest covers those bytes and no reader of this repository can check it.

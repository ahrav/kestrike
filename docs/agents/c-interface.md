# C interface

Read this before you link Kestrike's C interface into a program, or change a file of `crates/kestrike-c/` or under `crates/kestrike/src/native/hosted/boundary/`. It states what a C or C++ caller relies on beside the header's own text. The calls keep the meaning of the hosted client's: [the hosted client's guide](hosted-client.md) states each outcome, each instant, each field of the configuration and what production use still needs from outside this code, and this guide repeats none of it.

## What the C interface is

A program includes one header, `crates/kestrike-c/include/kestrike.h`, valid as C11 and as C++17, and links one shared library, `libkestrike_c.so`, the one `cargo build --locked --release -p kestrike-c` builds. It starts the hosted client once with `kestrike_start`, takes the runtime's handle with `kestrike_handle`, reads the clock and the counters through it with `kestrike_now_us` and `kestrike_counters`, and ends with `kestrike_stop`. `kestrike_version` answers the ABI's generation.

The code stands in two places:

- **The boundary** (`crates/kestrike/src/native/hosted/boundary/`), a module of the hosted client in the cache crate: the `#[repr(C)]` records, every read and write through a caller's pointer, the checks, the token tables and one function for each call. Its cases run over the hosted client's start that skips the native stages, which is visible in that crate alone.
- **The exported items** (`crates/kestrike-c/src/lib.rs`), one for each call the header declares. An item's body is one call of the boundary's guard around the boundary function of its name. It holds no logic, and a case of the crate's `header` target holds the root to that form and the exported names to the header's.

The header is written by hand, with no generator. It states a constant for every enumerator and one for the version.

## Built against the header of the library it loads

A program is built against the header of the library it loads; one built against a header of another revision is rebuilt. The rule is the ruling of 19 December 2026 on the C record's two head words, in its words:

- "The first word of the C configuration record is the record's size, and the second is the header's ABI version. The header gives one initializer that writes both words. They stay the first two members in every version, and they belong to the C record alone."
- "The ABI version is one number: the header defines it as a constant, the initializer writes it as the second word, and the library's version call returns it. The committed ABI table holds the three as equal. The number moves in every change that moves a committed ABI literal, a row of that table or the list of exported names, also where the record's size stays the same. A later C mapping moves the pins it touches and the number in one change."
- "From the first ABI on, the C start takes a pointer to a record whose two head words are readable. It reads those two words alone and first, the size and then the version, and it refuses unless the size equals the library's own size of the C configuration record and the version equals the number that the version call returns. It forms no reference to the whole record until both hold. A caller built against another header rebuilds with the matching one, also where its record would otherwise fit."
- "It reads as CD2's `Config`, the start error for a configuration, ahead of any native step. It is not `Started`, and it is no new member of `StartError`. `ConfigError` names a refused field, and the two words are no field of the `Config` table, so this refusal names no field of that table: the header and its guide state which C code a caller reads for a mismatch of the size or of the version, and the committed ABI table pins that code's value."
- "At that return the start has read nothing else of the record, taken no native step and mapped no memory. It has written no out-parameter, reserved no latch and started no thread. The refusal does not spend the process's one start: a caller that corrects its record can still make its first start in the same process."
- "The caller passes the size of its counters record. Unless that size equals the library's own size of the counters record, the call refuses with the C form's invalid-argument result and writes nothing, no partial CD10 result either."
- "Beyond the two head words, the library reads no record at another size or version. It copies no prefix of the smaller of two sizes and fills no missing tail. The equality checks one compiled layout and chooses no layout at run time. A proposal to take another size or version, by a prefix copy or a filled tail as well, reopens this rule for a new ruling."

The C code a caller reads for a mismatch of the size or of the version is `KESTRIKE_START_CONFIG_RECORD`, one code for both, and the library writes no other code for it. The start compares the two head words ahead of every other refusal but one, a `config` that is null or off a word's alignment and so cannot hold them: a mismatched header returns that code whatever `result` is and wherever the record stands, since a caller built against another header need not hold this header's alignment. Behind matching head words a null or misplaced `result`, and a `config` off the record's alignment, return `KESTRIKE_REFUSED`. The initializer is `KESTRIKE_CONFIG_INIT`. The invalid-argument result of the counters' call is `KESTRIKE_REFUSED`. The committed ABI table the ruling names is the table of the test target that pins the layouts and the exported names; until that target stands, the header's constant, the initializer's word and the version call's answer are held equal by the `header` target's probe.

## What a call returns

Every call but `kestrike_version` returns an `int32_t`:

| Result | Meaning |
| --- | --- |
| `KESTRIKE_OK` | The call did what it was asked and wrote its out-parameter. |
| `KESTRIKE_REFUSED` | The library refused an argument: a null pointer, a pointer off its record's alignment, a count or a length above its cap, a number that is no member of its enumeration, a size that is not the library's own, or a token that names nothing, a spent one among them. Nothing was written and nothing changed. |
| `KESTRIKE_PANICKED` | A panic inside the call, which the one guard caught. No unwind crosses a C frame. From `kestrike_start` or `kestrike_stop` it says that the polling thread may have ended with no release run, and the process then stays alive until the host or the device is confirmed contained from outside. |

A call that returns anything but `KESTRIKE_OK` wrote no out-parameter. `kestrike_version` returns the version, and 0, a number no generation holds, where it panicked.

`kestrike_start` alone returns more: its start error, one number for each kind. The specification numbers none of them; the header does:

| Numbers | Start error |
| --- | --- |
| 3, `KESTRIKE_START_STARTED` | The process's one start is taken: a start is under way, or an earlier one took it, whether it came up, was stopped since, or failed behind the point that spends it. It names no runtime and no token. The number 4 is reserved and names no start error. |
| 100, `KESTRIKE_START_CONFIG_RECORD` | The record's size or version is not the library's own. |
| 101 to 124, `KESTRIKE_START_CONFIG_*` | A refused configuration, one number for each field name the hosted client's `ConfigError::field` gives: 101 to 123 in the order that function names those fields, and 124 for `slots`, which took the next free number. The header states the record's member beside each. |
| 200 to 218, `KESTRIKE_START_STAGE_*` | A refused stage, one number for each: the polling thread, the bring-up's sixteen stages in the start's order, the client's memory, the driver. |

A later field name or stage takes the next free number of its range and moves none. A refused stage's cause, its release and its stages' times stay with the Rust start: the C start gives the stage alone. A stage's number that the start returns says that no device reaches memory the release behind it kept. Where the release is held in the device's reach, the start returns no number: it does not return, as [a start that does not return](#a-start-that-does-not-return) states. The number does not say whether the release ran to its end, and this stays a stated limit of the interface: a held release keeps the memory of the held stage and of every stage behind it for the life of the process. [The hosted client's guide](hosted-client.md#starterror) states which failed starts may be tried again in the same process.

What else a call answers is a member of its out-record. A value that can be absent stands beside a presence member with two named values, `KESTRIKE_ABSENT` and `KESTRIKE_PRESENT`; the library writes no zero there, and zero is a member of no enumeration. In the words of the specification's ruling on absence: "Absence is an `Option` in the Rust contract and an explicit presence value in the C header, never zero. It means the driver did not observe the fact, never that the owner gave no status or sent no reply."

Outcomes and wire statuses are two sets of numbers. The header states all thirteen outcomes, the containment's among them, which no call writes yet. In the ruling's words: "Outcome 7 (`Pressure`) is only for a GET the owner refuses under pressure before the engine hands out any bytes, never for a PUT; the C header must say so and distinguish the driver's outcomes (3 `Published`, 6 `Failed`, 7 `Pressure`, 8 `Unknown`) from wire statuses (3 `Contended`, 7 `RequestPressure`), and the C completion must carry a failed PUT's status and endpoint with explicit presence values, never a zero sentinel."

## The configuration record

`kestrike_config` holds, behind the two head words, one member for each leaf value of the hosted client's `Config`, under the leaf's name; [the hosted client's guide](hosted-client.md#config) states each one's meaning and its bounds. The members whose Rust type has no width in the contract:

| Member | Form |
| --- | --- |
| `pools`, `nodes`, `peers`, `clients`, `slots` | A list: a pointer and a count, `pools_count` and so on, of at most `KESTRIKE_LIST_CAP` elements. A pool's `kind` is a `KESTRIKE_POOL_*` value; a node is an index below 1,024; a peer is its IPv4 address, four octets in network order, and its base port, a number in the host's byte order, as the client's own `port` is, so a program that copies from a `sockaddr_in` passes `ntohs(sin_port)`; a client is one record of the engine's client configuration; a slot is its shard, from 1, and its endpoints, each an index among the clients, as a list of its own. The slots' counts of endpoints together are at most `KESTRIKE_LIST_CAP` as well, and a record above that is refused as a count above its cap is. |
| `hugepage_dir`, `mappings` | A path: a pointer and a length in bytes, `hugepage_dir_len` and `mappings_len`, of at most `KESTRIKE_PATH_CAP`, with no terminator. |
| `key` | The principal's credential: `KESTRIKE_KEY_LEN` bytes behind a pointer. |
| `batch`, `engine_bytes` | `uint64_t`; a value that fits no size of the host is refused. |
| `recovery_us`, `teardown_us` | The two deadlines, in microseconds, as every other time of the interface. |
| `page`, `no_iommu` | A `KESTRIKE_PAGE_*` and a `KESTRIKE_NO_IOMMU_*` value. |

A null pointer beside a count or a length of zero is the empty list or path, which the hosted client's own checks then refuse by their field. The boundary judges no value of the configuration: it refuses with `KESTRIKE_REFUSED` only what no configuration can be formed from, and every bound is the hosted client's, returned as its field's number. The library reads the record, its lists, its paths and its credential inside the call and keeps no pointer of them.

Three rulings on the specification bind the record in words:

- The credential: "The C interface's brief maps the credential to the same 32 bytes; its value and meaning do not change." It is no object key.
- The client's batch: "For each peer, `ClientConfig.batch` must be 1 through 64 inclusive; refuse an out-of-range value as `Config` naming `batch` before any native step." "The C interface carries the bound in words, with no new configuration member or exported symbol and no change to the ABI test." The refusal reads `KESTRIKE_START_CONFIG_CLIENTS_BATCH`.
- The byte limit: "No C layout, header or symbol is added; propose any C mapping of the field, call or member separately, with its ABI test in the same change." The record maps the hosted client's byte limit as `engine_bytes`, required and with no default, and its refusal reads `KESTRIKE_START_CONFIG_DATAPLANE_ENGINE_BYTES`. The hosted client this boundary stands on has no public sizing call, so the interface has none.

## One start for a process, and no fork

A process starts one runtime: a second `kestrike_start` returns `KESTRIKE_START_STARTED`, also behind a stop. The one start is held for one loaded image of the library: a process that links the hosted client directly and also loads this library holds two, and is outside what the interface promises. The limit on a fork applies to the C interface as text, and the interface has no call for a fork and no value for a copy. In the ruling's words:

- "The hosted client runtime belongs to one process: the one that calls `start`. From that call until that process exits, do not fork it. Create every other process your service needs before `start`. A `Config` refusal before any native step opens no window. A failed start after a native step, a returned `stop` and containment all leave the window open."
- "Copying that process's address space during the window falls outside the contract. This includes `fork` and a clone with a separate address space (`clone` or `clone3` without `CLONE_VM`), even if `exec` follows at once. It includes a library call that forks to start a program. This makes no claim about a program started without a copy or about the safety of any child start."
- "A call on an inherited `Handle` may never return. Do not stop or drop an inherited `Runtime`: a drop is itself a stop. A copy that calls `exit` or returns from `main` can run the native libraries' cleanup on the device its parent still serves. Neither process can count on undisturbed service or release. The runtime neither detects nor refuses this use. Creating processes first does not let them start several runtimes on one binding. The second-start refusal and the state directory's lock still apply."
- "The limit ruled for this milestone also applies to the C interface. Its header's guide must state the limit as text. The C interface adds no export for a fork and no value for a copy."

## A start that does not return

`kestrike_start` does not return where a refused stage's release is held in the device's reach. The hosted client reads that from the refusal by one rule, the one its client program's start asks: the port's attach was attempted, the release is held, and it shows no proven stop of the port. The device may then still reach the memory that release kept, and an exit would hand that memory back. So the library holds the calling thread for the life of the process, as the client program holds its own, and writes nothing through `result`. Ahead of the hold it attempts one line on the error stream, the client program's own: `the release of the client's dataplane held with its port's stop unproven`. The process is to stay alive until the host or the device is confirmed contained from outside.

A service that cannot lose the thread it starts on calls `kestrike_start` on a thread of its own. The call also does not return where the port's stop itself stays unproven and the hosted client holds its polling thread: both states leave memory the device may still reach, and both bind the process the same way. Every other refusal returns its number.

## The tokens, the threads and the stop

A runtime and its handle are each named by a token, a `uint32_t` slot and a `uint64_t` generation. A token is compared by its two members, never by its bytes: the record holds padding between them. The all-zero token names nothing, and a token that names nothing is refused with `KESTRIKE_REFUSED`.

- `kestrike_start` writes the runtime's token, and `kestrike_stop` spends it: a second stop is refused. The token is spent ahead of the stop's own work, which is what closes admission, so a refused stop does not show that admission has closed: only the stop that returned its report shows it, and a request admitted between the two reaches its one terminal by that stop.
- `kestrike_handle` writes the handle's token, the same one at every call for one runtime. A stopped runtime is refused, so a program takes the handle ahead of the stop. The library keeps a runtime's handle from the first of those calls until the process exits: the clock and the counters stay readable through its token behind the stop, and a runtime whose handle was never asked keeps nothing behind its stop.

Any thread may make any call, and a token is plain data that threads share by value. The boundary's tables stand under one lock, which is held for a lookup alone: no call of the handle, no stop and no copy of a caller's bytes runs under it. `kestrike_stop` returns behind the release, as the hosted client's stop does, and does not return where the port's stop stays unproven.

The library stops no runtime when the process exits. A return from `main`, an `exit` and a signal under its default disposition each end the process with the runtime up: the ordered release does not run, the port's stop is not proven and no request is given the stop's outcome, so the host is left as a death by signal leaves it. A program takes the signal its manager sends in a handler or a waiting thread of its own and calls `kestrike_stop` in ordinary code, ahead of its return from `main`. The stop's report gives `KESTRIKE_OUTCOME_STOPPED`, the outcome the stop gave each request that had no terminal; a put that still waited in its entry ended `KESTRIKE_OUTCOME_NOT_STARTED` instead, in its own completion. The outcome is absent where the release shows no proven stop whose proof the registration accepted. The report also gives the release stage the release is held at, absent where nothing is held. A release held with the outcome absent leaves memory the device may still reach, and the process stays alive until the host or the device is confirmed contained from outside; one held with the outcome present leaves the device stopped, and the process may end. [The hosted client's guide](hosted-client.md#stopreport) states what a held stage keeps.

## The counters

`kestrike_counters` writes one snapshot: the handle's three counts and the engine's two reports, the fetch counters with the parked answers among them and the refusals of a get at admission, each report under a presence member. The entries in use and the busy refusals are read at the call; the late results add the table's count at the call to the driver's as the last finished turn left it. The boundary fills the record by naming every field of the handle's counters and of both engine types, so a later member stops the build until its C mapping is proposed.

The record maps what the hosted client's counters hold. They hold no native link and no port count, so the record has no member for either. In the specification's words on the port's counts: "No C layout, header or symbol is added. Propose any C mapping of the counts, the instant or the note separately, with an ABI test of both struct layout and exported symbols in that change."

## Changing the interface

- A new member of the hosted client's configuration, counters or an enumeration stops the boundary's build at the match or the literal that names every member. Give it the next free number of its range or its member of the record, state it in the header, and move the ABI version with the pins in the same change.
- Run `cargo test -p kestrike --lib -- native::hosted::boundary` and `cargo test --locked -p kestrike-c` after a change to the boundary, the exported items or the header. The second needs the host's `cc` and `c++` and the native install, and has no skip.

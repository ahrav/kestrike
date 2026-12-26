# Hosted client

Read this before you link the hosted client into a service, or change a file under `crates/kestrike/src/native/hosted/` or `crates/kestrike/src/net/driver/`. It states what a service may rely on: the calls, each outcome, the instants, the buffers and copies, each field of `Config`, and what production use still needs from outside this code.

## What the hosted client is

A service calls `start(Config)` once in its process, takes a `Handle` for each thread, submits gets, puts and invalidates, reads one `Completion` for each request, and ends with `Runtime::stop`. The calls and the types they return stand in `kestrike::native::hosted`, a completion's `Outcome` among them. The engine's and the bring-up's own types that `Config`, the counters and a start's report carry keep their own paths: `ClientConfig`, `FetchReport` and `AdmissionRefusals` under `kestrike::net`, the values of an endpoint's row, `SessionObserved`, `SessionState` and `ActiveSession`, under `kestrike::net` as well, with `Shard` and `Tenure` under `kestrike::net::ownership`, `PoolSpec`, `HugepageSize` and `NodeMask` under `kestrike::storage`, and the bring-up's `Stage`, `Release` and `DmaPolicy` under `kestrike::native`. `Release` is the bring-up's alias with one parameter, the error type of its caller's own stage, and `StageRefusal::release` and `StopReport::release` hold it as `Release<Infallible>`: a hosted client's stage holds no device beside the port and refuses nothing. This guide writes the bring-up's stage as `bringup::Stage`, apart from the start's own `Stage`. No public type of the hosted client has a generic parameter or a lifetime.

Three parts do the work:

- **The handle** (`crates/kestrike/src/native/hosted/handle.rs`) and its lock (`crates/kestrike/src/native/hosted/lock.rs`): one mutex over a fixed completion table (`crates/kestrike/src/net/driver/table.rs`) that every handle and the polling thread share. A handle owns no native memory.
- **The polling thread**, named `kestrike-client` (`crates/kestrike/src/native/hosted/runtime.rs`): it runs the dataplane's bring-up (`crates/kestrike/src/native/bringup.rs`), owns every value that is not `Send`, turns the request driver, and runs the ordered release at the stop.
- **The request driver** (`crates/kestrike/src/net/driver/mod.rs`): one engine client for each endpoint of its configuration, which is one client here, for the runtime's one owner endpoint. It reads no clock, starts no thread and touches no device; the polling thread passes it the time and calls its turn.

This runtime serves one owner endpoint: one peer, one engine client, one slot, whose shard the configuration declares ([The slot's declared shard](#the-slots-declared-shard)). Every key goes to that endpoint.

| Value | Width |
| --- | --- |
| A key | `[u8; 32]` |
| The principal's credential | `PrincipalKey`: the same 32 bytes, as a type of its own ([The principal's credential](#the-principals-credential)) |
| An instant | `u64` microseconds on the runtime's one monotonic clock |
| A length, a time to live, a key epoch, an endpoint's index | `u32` |
| A cache version, a generation, a count: of refusals, of late results, of the entries in use | `u64` |
| The bytes written on a loan | `usize` |
| A wire status | `u16` |
| An outcome, a refusal cause | `u8` |

`Option` marks what can be absent. The number 0 never does.

### One owner a process, and what one owner holds

A client process serves one owner. `Config` is refused where its client list, its dataplane's peer list or its slot list holds more than one entry ([Fields](#fields)), and a process takes one start ([One start in a process](#one-start-in-a-process-and-which-failed-starts-may-be-tried-again)). The request driver below serves one engine client for each endpoint it is configured with, and the hosted configuration gives it one. So each owner beyond the first takes one more client process on the client's host, with a network interface of its own, an arena of its own and a polling thread of its own, which never sleeps at the product's setting and holds the one CPU it is pinned to ([The polling thread's CPU](#the-polling-threads-cpu)). A process reserves no CPU: two client processes whose threads are allowed the same CPUs can pin to one, so a service that runs several gives each a CPU set of its own.

That cost matters where one owner cannot hold a workload, since the answer is then more owners. An owner's start values are planned from three keys of its configuration, `volume_bytes`, `keys_max` and `object_bytes` (`crates/kestrike/src/host/plan.rs`). Two ceilings stand that no key of that file sets:

- **Keys.** The storage's memory, with its index, is charged to an engine budget of 256 MiB, and the charge grows with the key count and with the volume's payload units. A search over the plan's own constructor, at this tree's constants, finds the largest `keys_max` that plans for an object that rests in one extent: 915,933 keys on a volume of 16 GiB, 880,462 on one of 256 GiB and 766,961 on one of 1 TiB. An object of 1 MiB spans five extents, and such a sizing plans 305,311 keys on 16 GiB. That figure is what the plan admits and not what an owner stores: the plan builds no sequence arena, so a storage started from it refuses each fill of two extents or more, and the largest object one owner holds is one extent's payload ([The two byte limits](#the-two-byte-limits)).
- **Volume.** The warm load's guard holds one bit for each object slot and each payload unit of 4 KiB, and the plan holds it to 64 MiB. The same search finds the largest `volume_bytes` that plans just under 2 TiB: 2,199,019,945,984 bytes at 1,024 keys of an object that rests in one extent.

A plan refused at either ceiling names the three sizing keys together, and its words say what lowers the charge: at the engine budget fewer keys, an `object_bytes` of fewer extents or a smaller `volume_bytes`, and at the guard fewer entries or a smaller `volume_bytes`. Each says that a sizing which needs its keys as they are needs more than one owner. A workload above a ceiling takes a second owner, and with it what the first paragraph states. No count of owners lifts the largest object.

### What production use still needs

The hosted client opens no production gate, constructs none and adds none of its own. Linking it changes nothing about which builds can serve. Its own cases run over the bring-up's scripted stages and over a simulated link, and no run on a device stands behind this guide. These controls stand outside it, and each stays closed in a default build:

- **An owner to talk to.** An owner's host composition takes a `HostGate` (`crates/kestrike/src/host/gate.rs`). Its constructors `HostGate::qualified` and `HostGate::serving` compile in the crate's test builds alone, and `HostGate::lab` compiles only under the cfg `kestrike_lab`, which no manifest, Cargo configuration, workflow or unit file sets; the lane script sets it for its lab lint and lab test steps alone. So no shipped binary starts an owner process, and a hosted client in production has no owner to reach.
- **A standby and a takeover.** The reconciler's automated writes take a `StandbyGate`, and the operator's steps (the release of a hold, a retirement flip) take an `OperatorRelease` (`crates/kestrike/src/failover/reconcile.rs`). `StandbyGate::qualified` and `OperatorRelease::diagnosed` are `#[cfg(test)]`; `StandbyGate::lab` compiles under `kestrike_lab` alone. So no production path moves a shard to another owner.
- **The decision to open a gate.** `docs/runbooks/failover/RB-activation.md` holds each condition of activation that no code enforces. Its step that decides to open the gate is marked TWO-PERSON-REQUIRED. No change to the hosted client changes or signs that record.
- **Containment from outside.** A start or a stop that cannot prove its port stopped holds the process and its memory, and so does one that ends with no proven stop of a port and cannot show its network function's bus mastering off ([Containment](#containment-and-the-boot)). Ending that process is safe only after the host or the device is confirmed contained by a control outside this code. The runtime gives no such confirmation.
- **One process, no fork.** The runtime belongs to the process that calls `start` ([No fork](#no-fork-across-the-runtimes-life)). The service's own process model has to keep that.

To check the first two: `grep -n 'cfg(test)\|cfg(kestrike_lab)' crates/kestrike/src/host/gate.rs crates/kestrike/src/failover/reconcile.rs`. The source rule in `crates/kestrike/src/gates_closed_tests.rs` holds those attributes.

### What a linking build needs, and what a service's tests have

A service that links the hosted client builds for 64-bit Linux, also for a test that opens no device: `kestrike::native` is compiled for that target alone (`crates/kestrike/src/mod.rs`), and on it the crate links its native bindings, `spdk-sys`, whatever the service calls.

- The build needs the pinned SPDK install with the project's native patches applied, its bundled DPDK static archives, the matching headers and the install's static pkg-config metadata, read from `SPDK_PKG_CONFIG_PATH`. The pinned versions are the ones `crates/spdk-sys/src/lib.rs` states under "Prerequisite install" and `crates/spdk-sys/build.rs` checks; this guide repeats no figure of them. The build script fails, naming the prerequisite, where the metadata, an archive, the pinned version or the headers are missing or differ, and where the symbols of the NVMe archive or of the environment archive lack the mark of that archive's patch. It reads no symbol of the ENA driver's archive, so a build that passes does not show that the linked driver holds its two patches, the one on a failed copy of the metrics among them.
- On aarch64 the consuming build's flags carry the LSE target feature (`-C target-feature=+lse`), as the crate's own check in `crates/kestrike/src/mod.rs` asks: the repository's Cargo configuration sets it for builds started inside the repository, a build there that sets its own `RUSTFLAGS` or `RUSTDOCFLAGS`, or the `CARGO_ENCODED_` form of either, carries the flag in the variable it sets, and a build started outside the repository carries the flag itself, in `RUSTDOCFLAGS` as well where rustdoc reads the crate, to document it or to run its doc tests.
- The loopback is for this crate's own tests. The entry that runs the polling thread over a simulated link and the bring-up's scripted stages are visible in the crate alone, so off the lab pair the hosted client offers no seam for a service's own tests. This is a stated limit: a service tests its own code against its own stand-in for the handle's calls.

### A first program and a first result

- **A first program.** The doc comment of `start` (`crates/kestrike/src/native/hosted/runtime.rs`) holds a service's use of the runtime from its start to its stop as a doc test: one `Config` with every field written out and each type at its public path, the start, one get with its wait, and the stop. Rustdoc builds the crate's doc tests outside the library, as programs that link it, so the program is built from outside the crate, as a service is, wherever the crate's doc tests run. Its start is refused as the next item states, and the lines behind the refusal are compiled and not run. The example's values are held to the configuration's checks alone, and no run on a device stands behind what a start judges behind its reservation, the reserve against the started port's receive ring, the fetch boxes and every charge behind the entries' debit among it ([Refusals behind the reservation](#refusals-behind-the-reservation)).
- **A first result with no device.** On a host where `kestrike-bind` has written no `mappings` file, as one whose network device it has not bound, a start whose configuration passes its own checks is refused as `Config`, naming `mappings`, ahead of any native step ([`StartError`](#starterror)). A start is refused at `Thread` instead, ahead of its read of the mappings, where the operating system refuses its polling thread or that thread cannot be held to a CPU below the native environment's limit on a core's number. A client's bind writes the `mappings` file: `kestrike-bind` with `--wc-manifest`, `--eni` and each `--peer`, run as root, into its state directory, which is `/run/kestrike` where `--state-dir` names no other. The head of `crates/kestrike/src/bin/kestrike-bind.rs` states the tool's words.
- **A first request with no device.** Only the crate's own cases run a request of the hosted client with no device, and they run from the repository. The runtime's cases over the bring-up's scripted stages and over the simulated link: `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test -p kestrike --lib -- native::hosted::runtime_tests`. The runtime's cases make their scratch directories under `HOME` and the temporary directory, and refuse a base where it or a directory above it is owned by another user than root and the caller, or is writable by its group or by others, but for a sticky directory of root's on the temporary directory's path. The request driver's cases over the simulated link: `CARGO_PROFILE_DEV_OPT_LEVEL=1 CARGO_PROFILE_DEV_DEBUG=line-tables-only cargo test -p kestrike --test net_unit -- net::driver_tests`. The cases this guide cites in `crates/kestrike/src/native/hosted/runtime_tests.rs` and `crates/kestrike/src/net/driver_tests.rs` are among them.

## `start`, `stop` and the drop

```rust
pub fn start(config: Config) -> Result<Runtime, StartError>;
impl Runtime {
    pub fn handle(&self) -> Handle;
    pub fn stages(&self) -> &[(bringup::Stage, u64)];   // microseconds to each bring-up stage's completion from the one before it
    pub fn stop(self) -> StopReport;
}
```

`start` checks `Config`, charges the completion table's entries, spawns the polling thread and returns once the bring-up has lent that thread its transport and receive view and the driver is built. It waits for no session: with no owner reachable, `start` still returns, and a request then ends `OwnerUnavailable`.

`Runtime` is the one owner and is not `Clone`. `Runtime::stop` closes admission, so every later `lend`, `get`, `invalidate` and `put` is refused `Stopped`. It then ends the polling thread's loop, which returns from the bring-up's body so that the ordered release runs, joins the thread, ends each request that has no terminal behind the proven port stop, as `Stopped`, or as `NotStarted` for a put that still waits in its entry, and returns the report. The driver has no closing call of its own and needs none: the runtime's body keeps the transport by a mutable borrow and the driver holds a shared borrow of that loan, so the port goes back to the bring-up's release whatever the driver holds or answers.

An orderly stop proves the port's stop and releases locally, and it gives the owner no notice: the turn that reads the close runs the driver no more and the driver is dropped with no closing call, so from that turn on no frame goes out for a request the stop ends, neither a CANCEL for a get nor a frame of an upload. A turn under way when the stop closes admission runs to its end first and can still send. Each such request ends in the table alone, as `Stopped` or `NotStarted`, and the owner learns nothing of that ending from the stop.

So a stop proves and releases on the client host alone. It sends nothing for a put it ends, and the owner can hold that put until the deadline its BEGIN named ([A put whose client has gone](#a-put-whose-client-has-gone)). The stop's report is read for stages still held, not for a verdict from the owner. A cancel around a stop is best effort: a service that wants a cancel sent cancels the ticket before it stops and gives up its answer, and a cancel that the polling thread has not handed to the driver when it reads the close, one behind the start of the stop among them, sends nothing.

Dropping a `Runtime` stops it the same way and discards the report. A service that wants to see the report calls `stop`. `stop` resumes a panic of the polling thread on its caller; the drop leaves it with that thread. A panic that `stop` resumes shows that the started port's stop has cleared the network function's bus mastering and read the clear back: a port still started when the thread unwinds runs that stop in its drop. Where the clear fails or does not read back, or the driver's stop fails, the supervisor holds the thread and the stop does not return. A panic that `start` resumes, where the polling thread unwound ahead of telling its answer, shows nothing of the function where the thread unwound behind the environment's probe and before the port held its receive pool. The panic names no stage, so the process is to stay alive behind a panic of `start` until the host or the device is confirmed contained from outside.

Nothing stops the runtime for a service. The stop runs only where ordinary code calls `stop` or drops the `Runtime`: a signal that ends the process, `std::process::exit`, a `Runtime` kept in a `static` and a panic in a build whose panics abort each end the process with no stop, so the release does not run and the port's stop is not proven. A service takes its manager's signal in a handler or a waiting thread of its own, leaves its loop, and calls `stop` from the frame that owns the `Runtime`; the runtime installs no signal handler. A process that is the first of its PID namespace takes no default action for `SIGTERM`, so there the manager's stop arrives only through such a handler.

Behind a stop, completions, the clock, the counters and the endpoints' rows stay readable through any handle. A `Lent` and a `Completion` held across the stop stay valid, and a `put` through that `Lent` is refused `Stopped`. Behind a proven stop every ticket answers, so a service finishes by taking or waiting on each ticket it holds and dropping each loan and completion it holds, and never by waiting for `entries_in_use` to read zero: an entry whose request the polling thread held at the stop stays occupied for the life of the handle ([Counters](#counters)).

### `StartError`

| Case | When | What ran |
| --- | --- | --- |
| `Config(ConfigError)` | A check of the configuration refused it, or the rule of owner, the lock, the read of its mappings, the rule of a client's inventory or the claim of the recorded network function did. `ConfigError::field` names the field. | No native step. No stage was acquired, and the corrected value starts in the same process. |
| `Started` | A second start in the process whose configuration passes, also after a stop, or while a start is under way. The configuration's checks run first, so a refused configuration reads `Config` here too. | No native step. |
| `Stage(Box<StageRefusal>)` | A stage refused. `StageRefusal` holds `stage`, `cause`, `release` and `times`. `stage` is `Thread`, `Dataplane(..)` with the bring-up's stage, `Memory` or `Driver`; `cause` is the stage's own error, a `Failure`. | The polling thread is joined and the bring-up's ordered release ran; `release` holds its stages in order, or the stage it is held at, and `times` the microseconds to each completed bring-up stage from the completion of the one before it; the first, the arena's, runs from the start of the polling thread's bring-up and holds its steps ahead of that stage. A refusal that returns speaks of this call alone: the call did not enter native initialization, or its network function's bus mastering read off; a start that cannot show that does not return ([Containment](#containment-and-the-boot)). |

The stages the hosted start adds around the bring-up's own: `Thread`, where the operating system refused the polling thread, its core is unreadable, or it is allowed a CPU at or above the native environment's limit on a core's number and none below it; `Memory`, the client's memory behind the bring-up's last stage (the release board, the polling side's own records, its list of the entries it drives and its two vectors, the source slots, the shard routes); `Driver`, the build of the request driver with its engine client and its request table over the lent transport. A refusal at `Memory` or `Driver` stands behind every bring-up stage, so the release that follows it starts with the port's stop and its proof and goes on through every pool, the registration and the arena in order. Like any release it can be held at a stage: `StageRefusal::release` holds the stages that ran, or the stage it is held at, and only a release that ran to its end freed what the start acquired ([Containment and the boot](#containment-and-the-boot)).

### `StopReport`

`StopReport` holds two fields. `outcome` reads `Stopped`, the outcome of each request that had no terminal, behind the port's proven stop; a put that still waited in its entry, which no turn had started, ends `NotStarted` there instead. The stop is proven where the registration accepted the port's proof: in a release that ran to its end, and in one held behind the registration's undo, which refuses while a leased device has not proved its stop. `outcome` is absent where the release shows no such stop, held at the port's stop, at a pool or at the undo itself: those requests got no outcome of the stop and end at their own deadlines. A release held at the undo reads as unproven whether or not the registration accepted the proof ahead of the hold: the report errs to the safe side there on purpose. `release` is the bring-up's release: its stages in order where it ran to its end, or the stage it is held at with the cause. Only a release that ran to its end, behind a proven stop, freed what the start acquired. A release held at a stage releases nothing behind that stage for the life of the process, the arena stays mapped, and the lock of the mappings' directory stays with the process.

### One start in a process, and which failed starts may be tried again

A process starts one runtime. A second `start` returns `Started`, also after a `stop` that returned, and takes no native step.

Whether a failed start may be corrected and tried again in the same process turns on one point: the place where the environment's initialization spends the start's reservation of the process's one native environment. `Environment::initialize_reserved` (`crates/kestrike/src/native/env.rs`) spends it once the environment's own configuration checks pass, ahead of its first native call. The stage's name alone does not tell the two sides apart:

- **Ahead of that point, the start is unspent and may be tried again:** every `Config` refusal, among them a mappings file of another host or another boot and a recorded network function that does not stand on `vfio-pci`, that shows another device than an ENA by its PCI id, or whose `config` does not open; a refused thread; an arena that failed with its rollback complete; and an environment stage that refused its configuration, where the arena's release then ran to its end.
- **Behind that point, a retry needs a fresh process:** an environment stage that failed in or behind its initialization, and every later stage, `Memory` and `Driver` included. A later `start` in that process returns `Started`.
- **Latched with nothing spent:** a start that ends with a mapping kept (an arena whose rollback the kernel refused to unmap, or an arena release that held behind a refused environment configuration) keeps its reservation, and so does a start that unwinds. A later `start` in that process returns `Started`.

### Containment and the boot

The bring-up's supervisor is the parking one. Where the port's stop stays unproven, or the teardown watchdog expires, the supervisor is asked to contain and parks the asking thread. The polling thread then never returns from the bring-up, so the `start` or the `stop` that waits on it does not return, and an implicit stop on drop does not either.

On a contained start or stop, the process and the memory it holds stay alive until the host or the device is confirmed contained from outside. Neither the return of a call nor the drop of a handle or of the `Runtime` is that confirmation. A release that returns with a stage held keeps that stage's memory for the life of the process as well. A present `outcome` shows that the release got behind the registration's acceptance of the port's stop proof. An absent one shows that the stop gave the requests no outcome, and no rejected proof: a release held at a pool or at the registration's undo reads so. At the undo it reads so whether or not the registration accepted the port's proof ahead of the hold, as where the teardown watchdog's thread cannot start or the unregistration refuses behind an accepted proof: the report errs to the safe side on purpose, so `outcome` is absent, the requests end at their own deadlines and no memory is released. Held behind the proven stop, at the port's close or a later stage, `outcome` is present and the memory stays for the life of the process. A `start` that returns `Ok` returned a running client. A stage's refusal or a stop's report that returns speaks of that call alone, by the rule this section states: the call did not enter native initialization, or its function's bus mastering read off, so that call leaves the process free to end, with its hold standing as a hold. `Started`, and each refusal ahead of native initialization, says nothing of another start of the process. A recovery of the transport that asks for containment while the runtime serves parks the polling thread the same way, behind the publication of the turn it belongs to: admission stays open, no further turn runs, and each request that turn left with no outcome then ends at its deadline through `take` or `wait`, `Expired`, or `NotStarted` for a put that still waits in its entry.

The environment's start probes the network function ahead of any port. The bus turns the function's bus mastering on, and the driver programs three pieces of the environment's own hugepage memory into it that the device writes: the admin completion queue, the event queue and the register-read response buffer. None is of the arena. A port's stop is the one step of a release that turns bus mastering off, and a start can end with no port stopped: refused at the port's attach, at the registration, or in the environment's stage at or behind its initialization. Where the port's attach got as far as the driver's configure and that configure's enable of the keep-alive event group took effect, the device posts events into that queue unasked.

Two things are kept apart. The ordered release closes a stopped port behind the undo. A port that a refused attach left open is closed, if at all, by the environment's exit handler at an exit through the C library's exit: that close frees those queues and is no verified clear of bus mastering. What stops the device's writes is a clear of bus mastering: a port's stop, the clear this section states, or the kernel's last close of the device at the process's end, which on a host without an IOMMU can come behind the return of the environment's pages.

The start claims its network function ahead of its environment: the inventory is this host's, from this boot, by the host's IDs as the bind stamps them, read only where no mount covers them; the recorded function stands on `vfio-pci` and shows an ENA's PCI id; and its `config` opens. A claim that is refused refuses the start as `Config`, naming `mappings`, with no native step and nothing written. A corrected state can start again in the same process once that call has returned; a call that overlaps it may read `Started`, and the program `kestrike-client` keeps its locks until its exit.

So where the bring-up's call returns at or behind the start's entry into the environment's native initialization with no stop of a port proven, the polling thread has the function's bus mastering shown off, once, ahead of what it reports. A stop whose release shows no proven stop of the port does the same. What the thread may do rests on what shows the start to control the function: a port of its own environment at the recorded address that reports the ENA driver's name and the recorded MAC. With such a port, the thread clears the function's bus mastering through the function's command register and reads the clear back. With none, as behind an initialization that failed or an attach that found no such port, it writes nothing, since the function may serve another driver and a read-back names a register and not its holder: it reads the command register once, and the function counts as stopped only where that read shows bus mastering off. Nothing is asked for a start that did not enter native initialization (every `Config` refusal, a refused thread, a refused arena and an environment that refused ahead of that call) and for a start or a stop that proved its port's stop. An initialization that failed without saying whether its probe ran counts as entered. A stop is proven where the release's stages hold the port's stop and, in a held release, the registration's undo behind it: the undo alone shows nothing of a port.

- Where the clear reads back as written, or the read shows bus mastering off, the function issues no memory request, and the call returns: a refused start its refusal, a stop its report, each with its held stage where its release held. A release held at a pool or at the registration's undo behind the port's own stop returns so where the thread's own clear reads back. Neither the read-back nor the read is a stop proof for the registration, a release that ran to its end or leave to start again in this process: the hold stands, no pool is released and no request gains an outcome. A function whose bus mastering reads off can still hold the queue addresses a probe programmed, so a return shows what the function does now and nothing of what its next user finds programmed.
- Where bus mastering is not shown off, the device may still write memory of the environment's, which the process hands back at its exit, and the call does not return. That is so where a read or the clear's write fails, the command register reads all zeroes, it does not read back as written, or, with no port that shows control, it reads bus mastering on; none of these is by itself a diagnosis of a broken host. The parking thread makes at most one attempt at one line on the error stream, and none where it cannot block `SIGXFSZ` and `SIGPIPE`; the park stands with no line. The line is `kestrike: the client's network function may still reach memory: no stop of its port is proven, and the clear of its bus mastering did not read back; custody stays held until the host is contained`, and its words are the same where no clear was made. The polling thread parks for good with the lock of the mappings' directory, also behind a release that ran to its end. `start`, `stop` and a drop of the `Runtime` wait on that thread. The client program makes its attempt at its end record first, whether or not the record's publication succeeds, and then parks its starter behind the same line; an unwind of its starter parks it as well, with no attempt at that record.
- Such a park is a hold and a failed recovery of the start's memory, as a containment is. It is no timeout: nothing in it lets a service, a service manager or an operator end or restart the process ahead of the host's or the device's containment from outside.

The rule reads no IOMMU mode: it is one rule with and without an IOMMU. Neither the clear nor the read frees memory or shows a return of pages. The rule does not reach a caller of the bring-up that is no hosted start, a polling thread that unwinds, or a process that is ended by force.

This start runs over the native stages with no mark of the boot, and a hosted client whose port stop stays unproven leaves none. So these limits hold:

- A client that cannot prove its port stopped parks with its memory held, and so does one that ends with its network function in reach. While the parked process lives it keeps the lock of its mappings' directory (and the program `kestrike-client` the lock of its state directory), and a start over the same mappings' directory cannot proceed, nor a start of the program over the same state directory; a start that names another directory is kept off from outside.
- A service unit's stop timeout ends that hold before the host is contained. Once the process ends, nothing keeps a later start on the same boot from taking the same hugepage pool. Ending the unit does not prove that the device stopped writing to memory.
- The limit holds for a start that fails as for one that served, whoever asked for containment.
- The rule for the client program on a lab host: "A cycle whose stop stays unproven ends the run on that boot, and the host is rebooted before a further serve." The same holds for a linked `start`: reboot the host before a further start.
- A release freed every hugepage only where it followed a proven stop. No device run of the unproven path stands behind these sentences.
- The environment can retain hugepages until the process exits: a completed stop need not return those pages, and a service that lives on behind its stop can still have up to the environment's share of them allocated, the pages that left the free count across the environment's stage. The counts do not identify which stage kept a page. A containment or a death by signal shows no return of pages.
- No run on a device stands behind the clear that a start makes where it ends: its cases run over the scripted stages and a scripted function. Which event groups the device has enabled while no event configuration was sent is not read. The order in which a process's exit returns a page and closes the device is read in the pinned native sources and in the kernel's stable tree at v6.12.120; the distribution's kernel is not read.

**Stated ahead of its code.** A mark of the boot is laid ahead of a start's first use of the arena or a device, kept unless the stop is proved, and read by a later start on that boot, which is refused before it takes the arena or touches a device. The library holds the mark's three acts (`crates/kestrike/src/bind/boot_mark.rs`), and the lab build's owner start keeps the rule for its own state directory: it reads the mark under the owner lock ahead of its bring-up, and lays one where its configuration lists its host as one that may run without an IOMMU. This start has no such mark and makes no such refusal. It runs the bring-up's own entry over the native stages and adds no path around the arena's stage, so a mark read there binds it.

### No fork across the runtime's life

The runtime belongs to one process: the one that calls `start`. Create every other process the service needs before `start`. From that call until the process exits, do not fork it. A `Config` refusal ahead of any native step opens no such window. A failed start behind a native step, a returned `stop` and a containment all leave the window open.

Copying the process's address space in that window is outside the contract. That covers `fork`, a clone with a separate address space, a child that runs a new program at once, and a library call that forks to start a program. A call on an inherited `Handle` may never return. An inherited `Runtime` is neither stopped nor dropped: a drop is itself a stop. A copy that ends through a normal exit can run the native libraries' cleanup on the device its parent still serves. Neither process can count on undisturbed service or release. The runtime detects and refuses none of this. Creating processes first does not let them start several runtimes on one binding: the second-start refusal and the lock of the mappings' directory still apply.

The program `kestrike-client` (`crates/kestrike/src/native/hosted.rs`) starts through the runtime's own start: its words `serve` and `start-fail` run the bring-up on the polling thread of a runtime they hold, a served start ends in `Runtime::stop`, and the program has no other way to start. `serve` is a client host's lifecycle and its service: the bring-up, the ready record, the request words, the stop and the return of the host's pages. Its client is the words' own: the principal, the owner endpoint's identifier, the slot's shard and the request-slot cap are words, the key comes from the words' key file through the owner's loader of principal keys, and the program builds in the values its words do not give. The word `--slots` caps the client's requests in flight and declares no slot of the driver's table, which `--shard` alone names. The rig of its polling thread lends that client's driver the port's own transport, as the public `start` does, so a served start opens a session on the owner at its peer and is held to the reserve a linked `start` is held to; the transport that sends and receives nothing is compiled for the cases alone, and no word, field or constructor selects it. Behind its ready line the program answers its request words over a socket of its state directory: `fill`, `put`, `get`, `miss`, `concurrent-gets` and `loaded-stop` each call the runtime's `Handle`, and `status` replies with the facts those steps recorded and calls nothing. It records a start in an end record and judges it with `check`. The records of a client that stops and of a client whose start fails share one precondition of their process: between the first count of free hugepages and the `check`, no copy of the starting process lives, and no process but it holds the state directory's lock. That lock isolates no count: the counts are the host's. So the records are evidence of this start only under the conditions the program's module states under COUNTS as well: between the first count and the `check` no other user of hugepages takes, returns or reserves a page, and each pool of a page size the start uses holds and allows no surplus page and keeps its size. A count below the level shows a deficit of the host and names no stage and no copy. `check:running` says that some process holds the lock, which need not be the serving one.

## `Config`

`Config` is one owned value. `start` checks it ahead of any native step and refuses with a `ConfigError`, whose `field()` names the field, a nested one by its path. The checks call the arena's validator (`BufferConfig::validate`), the engine's endpoint validator (`EndpointConfig::validate`), the engine's range check of the session caps (`Caps::in_range`), the engine's check of the fetch ladder (`FetchConfig::check_ladder`) and the request driver's check of its session policy's two values (`SessionPolicy::check`) and copy none of them. They add only the bounds no validator holds.

### Fields

| Field | Meaning | Refused as `Config`, by the field named |
| --- | --- | --- |
| `dataplane.pools` | The arena's pools, each a kind, a count and a buffer length: the packet kinds `PacketReceive` and `PacketHeader`, and the `ReadResponse` buffers that a put's fragments leave from. | `dataplane.pools`: the arena's validator refuses the pools (no pool, a kind twice, a zero count or length, a buffer length that is no power of two of at least 4,096 bytes dividing the page size, a backing that overflows); a packet kind is missing; a receive buffer's data room is shorter than one whole frame; a packet buffer's room is one the native code does not take; the arena holds no `ReadResponse` buffer of at least one fragment. |
| `dataplane.page` | The hugepage size that backs the arena: 2 MiB or 1 GiB. | |
| `dataplane.nodes` | The NUMA nodes the arena binds to. | `dataplane.nodes`: an empty mask. |
| `dataplane.reserve` | Receive buffers the view keeps from data use. | `dataplane.reserve`: a reserve at or above the receive pool's count. |
| `dataplane.descriptors` | Descriptors of the payload pool. | None ahead of a native step; see below. |
| `dataplane.batch` | Datagrams one transport call carries at most. | `dataplane.batch`, as `DataplaneBatch`: a batch for which the burst cannot form its retained state, by the burst's own charge over the batch, the peers and the `ReadResponse` buffers. No width of the batch is judged ahead of a native step, and a batch of zero is refused at the burst's stage; see below. |
| `dataplane.port` | This host's base UDP port. The transport sends from the 8 consecutive ports that start there. | `dataplane.port`, as `Port`: a base port whose last source port is no port number, so a base port above 65,528, by the wire's own predicate and the dataplane's own count of source ports. |
| `dataplane.hugepage_dir` | The hugepage mount the native environment uses. | `dataplane.hugepage_dir`, as `HugepageDir`: a relative path, or one whose bytes are no UTF-8 or hold a NUL byte, the encoding by the function the environment's initialization itself calls. Whether the directory exists and is a hugepage mount is found at the environment's stage. |
| `dataplane.dma` | Whether this host may run with no IOMMU (`allow_no_iommu`). | |
| `dataplane.recovery` | The deadline of each in-place recovery of the port: the time after which the recovery's watchdog asks for containment, not the time by which the polling thread polls again ([A recovery of the client's own port](#a-recovery-of-the-clients-own-port)). | `dataplane.recovery`: a deadline of zero, which the watchdog reads as one already passed. |
| `dataplane.teardown` | The deadline of the release's watched steps together. It bounds when containment is asked, not how long a release takes or when `stop` returns. | `dataplane.teardown`: a deadline of zero, with which a release that runs as it should would be held at its first watched stage and containment asked for. A positive deadline is no promise that a release ends within it. |
| `dataplane.peers` | Each peer's address and base UDP port. This runtime takes one peer. | `dataplane.peers`, as `PeerPort`: a peer's base port whose last source port is no port number, by the same predicate as this host's. `dataplane.peers`, as `Peers`: any count of peers but one. |
| `dataplane.engine_bytes` | The bytes the start may charge: the limit of its one budget. It limits what the runtime charges, not the memory of the process. | `dataplane.engine_bytes`: a budget that is short for the entries' one debit, their buffers and their fixed bytes together, with the bytes needed, the limit and the first part past the limit, which reads `entries` ([The table's memory](#the-tables-memory)). |
| `mappings` | The absolute path of the `mappings` file in the state directory that `kestrike-bind` wrote for this host's network device. The start takes its devices and its peers' next hops from that file, so it holds the file to one rule of owner, the client program's: only root and the starting thread's user own and can write the file, its directory and every directory above it, and the path reads no entry of a proc file system. The start holds that directory's lock while the dataplane is up. The file is a client's inventory: it records this host's network device and no storage controller. An inventory that records a controller is an owner's, and the start refuses it, since the native environment may attach every device an inventory records. | `mappings`: a relative path, or one whose last component is not `mappings`. At the start: the directory, a directory above it or the file is one that another user owns or can write, or that reads as the kernel's overflow user's; the path reads an entry of a proc file system; the lock could not be taken; the file could not be read; the file's `eni.next_hops` names a next hop under an all-zero or a group MAC, or two MACs for one hop address (a peer's own address inside the device's subnet, the subnet's router for every peer outside it), a refusal that prints `Format("eni.next_hops")`; the file's `eni.ipv4` is the unspecified address, a loopback or a multicast address, the limited broadcast address, an address outside the subnet its `eni.cidr` records, or none of the addresses its `eni.addresses` saves, a refusal that prints `Format("eni.ipv4")`; the file's `eni.mac` is all zeros or a group address, a refusal that prints `Format("eni.mac")`; it records a storage controller, as an owner's inventory does, or no network device; the host's instance or boot ID cannot be read or stands under a mount, or it records another host's or another boot's devices; or the network device it records does not stand on `vfio-pci` or shows another device than an ENA by its PCI id, or its function's `config` refuses its open ([Containment and the boot](#containment-and-the-boot)). |
| `principal`, `key`, `key_epoch` | The principal the runtime authenticates as, its credential and the credential's epoch. The credential is a `PrincipalKey`, built by `PrincipalKey::from_bytes` ([The principal's credential](#the-principals-credential)). It stays out of every printed form of `Config`, and `Config` implements no equality. | `principal`: the client's own `principal` differs from it. No value of the credential is refused. |
| `clients` | The engine's `ClientConfig`, one for every peer in the dataplane's order. This runtime takes one. | `clients`: any count but one. |
| `clients[0].endpoint` | The owner endpoint's identifier, which every tag's domain names. | |
| `clients[0].caps` | This end's request-slot cap (`slots`) and window cap (`window`), met against the owner's at the handshake. | `clients.caps`: `slots` of zero or above 65,536, by the endpoint's validator; then a cap outside the engine's range, `slots` in `1..=MAX_SLOT_CAP` and `window` in `1..=MAX_WINDOW` (4,096), by the engine's own range check, as `ConfigError::Caps` ([A session cap outside the engine's range](#a-session-cap-outside-the-engines-range)). |
| `clients[0].fetch` | `retry_us` and `attempts`, the get's retry ladder ([A get that ends `Failed`](#a-get-that-ends-failed)), for which the engine states the two values a product ships (`FetchConfig::DEFAULT_RETRY_US`, `FetchConfig::DEFAULT_ATTEMPTS`); `window`, the fragments each get's window holds, clamped to `1..=4096`; `boxes`, the receive boxes the client may promise. | `clients.fetch.retry_us`: a retry time under the engine's low end (`FetchConfig::MIN_RETRY_US`). `clients.fetch.attempts`: a count of resends under the engine's low end (`FetchConfig::MIN_ATTEMPTS`). Both by the engine's own check, the retry time first. For `window` and `boxes`, none ahead of a native step; see below. |
| `clients[0].upload` | `retry_us` and `attempts`: the wait before a put's control frame is sent again, and the resends before a silent owner ends the put. | |
| `clients[0].bootstrap_retry_us`, `bootstrap_attempts` | The wait between handshake resends, and the resends per opening or accepted CHALLENGE. Under the session policy, allow more than the time from send to your client's read of its CHALLENGE or activating READY, including both paths and both ends' turns. A late poll can read before its next draw; the last HELLO's CHALLENGE can reopen an exhausted opening. Set the interval to at least twice the largest such time observed on your cell under your run's load; name its floor only from a recorded handshake exchange there. The opening time is no allowance for a reply; do not count on recovery after restart or takeover while replies stay late. Raising the interval raises the opening time, the resends and one more each one interval apart, which `backoff_ceiling_us` must cover. | `clients.bootstrap_attempts`: a count not above the engine's 2 CONFIRM repeats (`CONFIRM_REPEATS`), with which a handshake that an owner's restart interrupted could never start afresh. `clients.bootstrap_retry_us`, as `BootstrapRetry`: an interval of zero, or an opening time that a `u64` of microseconds cannot hold. No ceiling can cover such an opening time, so it is corrected at these two values. By the session policy's own bound. |
| `clients[0].batch` | Datagrams one poll receives at most, and request frames one poll stages at most: 1 through 64, the INVALIDATED frames the engine keeps between two turns. | `clients.batch`: zero, above 64, or above `dataplane.reserve`. |
| `slots` | The slots in configuration order, each a declared shard number (`shard`, from 1) and the endpoints that may serve it (`endpoints`, each an index among `clients`). This runtime takes one slot that holds endpoint 0 alone. The owner there is offered a request only while its activating READY named the declared shard ([The slot's declared shard](#the-slots-declared-shard)). | `slots`, as `Slots`: a list of no slot, which declares no shard; a declared number of zero, which is no shard number; and each list that the request driver's own rule of a slot list refuses over the one client, which is every list but one slot that holds endpoint 0 alone. |
| `key_function` | The function that maps a key to a slot, by the configured slot order and count alone, for get, put and invalidate alike. The configuration names it from a closed set of one member, `KeyFunction::KeyNumber`: byte 0 of the 32-byte key less 100, wrapping within a byte, modulo the slot count (`net::driver::key_number`). Bytes 1 to 31 are not read, and the declared shard number never places a key. This runtime takes one slot, so every key goes to it. Give every client of a service the same slot order, count and key function: nothing on the wire checks them. | No value is refused: the set has one member. |
| `entries` | Requests the handle holds at once: the entries of the completion table and of the driver's. | `entries`: fewer than `clients[0].caps.slots`; or the entries' debit cannot be formed, where the buffers' product, the entries' fixed bytes or their sum overflows, and nothing else. |
| `metadata_cap`, `body_cap` | Two separate inclusive byte limits, one pair for every get and put of the runtime ([The two byte limits](#the-two-byte-limits)). Their sum sizes each entry's one buffer. | "`body_cap`: both limits zero. One of the two may be zero; a table whose entries hold no byte at all is refused, since the table tells an entry's buffer from another's by its address and length, and buffers of no byte share one." The kind is `EntryRoom`, and one byte or more in either limit corrects it. |
| `idle_sleep_us` | The longest the polling thread sleeps between two turns while it holds no request: the period at which an idle runtime services its device. The service writes it, since `Config` has no default value. Zero is the product's value: the polling thread then holds one core and never sleeps, the form in which the product's latency is measured ([The polling thread's periods](#the-polling-threads-periods)). | |
| `backoff_ceiling_us` | The session policy's backoff ceiling, in microseconds: the most an opening of a session waits behind a failed one ([Which session policy this runtime has](#which-session-policy-this-runtime-has)). | `backoff_ceiling_us`, as `BackoffCeiling`: a ceiling below the client's opening time, `(bootstrap_attempts + 1) × bootstrap_retry_us`. By the session policy's own bound, which the driver's build runs again. |
| `silence_floor_us` | The session policy's silence floor, in microseconds: the least time from the admission of a request that ended in silence to the opening that silence starts. | `silence_floor_us`, as `SilenceFloor`: a floor below the larger retry interval of the client's fetch and upload. By the session policy's own bound, and by no other: a floor below the client's fetch ladder is taken. |

The first failing check decides, in this order: the arena, the recovery deadline, the teardown deadline, this host's base port, each peer's base port, the hugepage directory, the dataplane's batch, the mappings path, the count of clients, the count of peers, the slot list, the principal, the client's batch, the endpoint's shape, the session caps' range, the fetch ladder, the bootstrap attempts, the session policy's two values, the `ReadResponse` pool, the packet buffers' room, the entries' room, the entries against the slots, the entries' bytes against the budget.

Two of these checks read the pools ahead of any native step, and each names `dataplane.pools`.

- Give the hosted client at least one `read-response` buffer with room for a whole 8,192-byte fragment, even if you only get or invalidate. Size that pool in the arena you lend: the engine gets one source slot per buffer up to 65,536, not a separate slot setting or a reservation per put. An arena with no such buffer is refused as `Sources`. The engine and the request driver themselves admit a client with no source slot, which can only read; a hosted client puts.
- Allow at least 9,015 usable bytes per native receive buffer and at most 65,535 bytes including headroom. On a build with 336 bytes outside the usable room, including 128 bytes of headroom, receive strides of 16, 32 and 64 KiB fit; these are strides of that build's layout alone. Keep each `packet-header` buffer within the same upper bound including headroom; the check at load applies it to both packet kinds. A buffer outside these bounds is refused as `PacketRoom`, with the pool's kind. The check reads the native pool's and the port's own predicates and copies no number, and both native refusals stay in place behind it. A receive stride of 8 KiB is refused one check earlier, by the endpoint's own validator, whose frame it cannot hold.
- If start refuses your put source or receive room at load, correct `dataplane.pools` and start again in the same process: no stage ran and the start was not spent.

A configuration that passed these checks meets the same bounds again behind the reservation, where the request driver's build and the native stages keep their own refusals: the driver's of a client's batch above 64, the source slots' of a `ReadResponse` buffer shorter than one fragment, and the native pool's and the port's of a packet buffer's room.

### A session cap outside the engine's range

After the engine's endpoint check passes, the configuration calls the engine's own range check of both caps, `client.caps.in_range()`, and copies no comparison of it: "Slots must be in `1..=MAX_SLOT_CAP` and the window in `1..=MAX_WINDOW`. With the other bounds met, windows of 1 and `MAX_WINDOW` pass; 0 and `MAX_WINDOW + 1` return `ConfigError::Caps`, a variant with no field whose `field()` reads `clients.caps`." A value the earlier endpoint check refuses keeps that check's kind.

"At `start` the service receives `StartError::Config` for this refusal. No native stage has run and no start is spent; the service can correct the caps and start in the same process. The engine client keeps its own range check."

Passing the caps' check promises neither bound that stays on the polling thread ([Refusals behind the reservation](#refusals-behind-the-reservation)): the reserve against the port's effective receive ring plus the client's batch, and `fetch.boxes` against the clamped fetch window and the receive pool's data capacity.

### The slot's declared shard

`slots` declares, for the runtime's one slot, the shard number of the owner that serves it. The number is the operator's fact about the owner at `dataplane.peers[0]`. The runtime takes no shard from a READY.

- **READY is a check.** The request driver compares the shard that each activating READY of the owner names with the declared number: the first READY, a reconnect on a new session and a takeover alike.
- **An owner whose READY names another shard is offered no request.** No GET, PUT BEGIN or INVALIDATE frame goes to it. Each request ends with outcome 9, `OwnerUnavailable`, with no status and no endpoint. The fault stands until an activating READY at that endpoint names the declared shard.
- **The fault ends without a new start.** While requests arrive, the client opens a session with the faulted owner anew, at most once an opening time, so the fault ends once an owner of the declared shard answers there. An idle client opens nothing. The build reserves the declared shard's place, so no announcement of another shard can take it. A matching activating READY clears the shard fault; the slot can serve through that session only if the shared route binds its tenure.
- **The endpoint's row names the fault.** The outcome `OwnerUnavailable` does not say whether the owner is dark, the route does not admit its tenure, or its READY named another shard. The endpoint's row does for the last: its `fault` holds the shard that the owner's last activating READY named in place of the declared one ([The peer rows](#the-peer-rows)). The row is the last finished turn's: it shows a fault that stands, and it names no cause of a completion that an earlier turn decided, since a later READY can set or clear the fault ahead of the read.
- **Nothing on the wire checks the number.** Get and put frames name no shard. The declared number catches an owner of another shard at the bound address; it never places a key.
- **The program `kestrike-client` takes the number from its word `--shard`.** The program lends its driver the port's own transport, so the request driver compares the number with each activating READY of the owner at `--peer`, as for a linked `start`; a zero ends the start ahead of every stage.

### The principal's credential

"Build `Config.key` with `PrincipalKey::from_bytes`, its one public constructor, from exactly `[u8; 32]`. The constructor changes no byte and rules out no 32-byte value. The credential itself is not an object key: passing it to `Handle::get`, `Handle::invalidate` or `Lent::put` is a type error, not a runtime refusal. Those calls still take ordinary 32-byte object keys."

"`PrincipalKey` is `#[repr(transparent)]` over `[u8; 32]`. Only this crate can borrow its bytes; there is no public conversion back. Its `Debug` is redacted, no printed form shows a byte, and the type derives no `PartialEq`, `Eq`, `Hash` or `Ord`. `Config` does not derive equality over the secret." A service that compares two configurations compares their members and not the credential. No refusal of a credential comes from the polling thread.

### Refusals behind the reservation

Some checks need what a start acquires, so they refuse on the polling thread, behind the native stages, as `StartError::Stage`. Custody is released in order, and a retry needs a fresh process.

- **A zero `dataplane.descriptors`** is refused at the bring-up's payload pool stage. `Config` holds no validator of its own for it.
- **A zero `dataplane.batch`** is refused at the bring-up's burst stage.
- **The request driver's build and the engine client's own checks** refuse at `Driver`, with the start spent: a `fetch.boxes` below the clamped `fetch.window`; a receive pool whose data cap is below `fetch.boxes`, which the driver's build refuses as `DriverError::Boxes`; a reserve below the port's effective receive ring plus the batch; a budget that does not hold the driver's table, the request table or the client. The engine states no check of the fetch boxes that a start can call, and the ring is read from the started port: no line of the configuration's check reads `fetch.window` or `fetch.boxes`; the fetch core refuses boxes below its window inside the client's construction, and the driver's build refuses boxes above the receive pool's data capacity ahead of that construction, both at the start's driver stage. A `caps.window` outside its range does not reach this stage: it is refused at load ([A session cap outside the engine's range](#a-session-cap-outside-the-engines-range)), and the engine client keeps its own range check behind that.

### The arena's extent and what a host supplies

The arena's validator carves the pools in the order of the pool kinds (`PoolKind::ALL`, the `ReadResponse` kind ahead of the two packet kinds): each present pool starts at the next multiple of its buffer length and adds its span, its count times that length, and the last pool's end is rounded up to the page size of `dataplane.page`. The arena's backing is that figure of the validated configuration (`ValidatedBufferConfig::backing_len`), not the raw sum of the pools' bytes and not the arena's charge to the budget, which adds the pools' heap metadata: 1,024 receive buffers of 16,384 bytes with two response buffers of 8,192 and 508 header buffers of 4,096 back nine pages of 2 MiB, and one response buffer with 510 header buffers, the same sum of bytes, backs ten.

A host supplies that backing and, apart from it, room in the hugepage pool under `dataplane.hugepage_dir` for the native environment's initialization, the native pools' structures and the port's queues. The client program's counts of free hugepages are read at a start's boundaries and hold no peak between them, so a start and a release that pass its `check` are no provisioning recipe, and this guide names no minimum.

### The table's memory

The completion table's memory is process heap, allocated once at the start: `entries` buffers of `metadata_cap + body_cap` bytes each, every entry at both caps whether or not a request uses it, and for each entry the fixed bytes of its record in the table and of its waiter in the table's lock. `start` charges the total to its one budget of `dataplane.engine_bytes` in one debit, first, ahead of any allocation of the table or its lock and of any native step. The debit is formed in this order, each step checked: the buffers' product, `entries × (metadata_cap + body_cap)` bytes, exact; then the entries' fixed bytes; then their sum. The bring-up's stages, the client's memory and the driver charge the same budget behind it. The build sizes a record and a waiter from its own types, and this guide gives no number for either.

A debit that cannot be formed is refused as `Config` naming `entries`, and `entries` is named for nothing else of the budget. A budget that is short for the debit is refused as `Config` whose field is `dataplane.engine_bytes`, with the bytes needed, the limit and the first part past the limit, which reads `entries`, also where the buffers fit and the fixed bytes do not. So a count of entries is held to the stated budget also where the limits are small or one of them is zero. A configuration with both limits at zero is refused ahead of the debit and allocates nothing. The budget's use is unchanged, nothing is allocated and no stage is called either way. Nothing charges an entry's bytes a second time, on a lend or elsewhere, and the request driver's own records stay the driver's charge.

The budget limits what the runtime charges, not the memory of the process: the debit is no bound on the heap. The block that a runtime and its handles share for each start is outside it, and so is the storage of the endpoints' rows that the start allocates beside it, one row an endpoint ([The peer rows](#the-peer-rows)).

**Stated ahead of its code.** Every shortage of the budget is refused as `Config` whose field is `dataplane.engine_bytes`, with the bytes needed, the limit and the first part past the limit. At this head the entries' debit alone is held against the budget at load. A budget that holds it and is short behind it is refused at the stage whose charge passes it, as `StartError::Stage`: a stage of the bring-up, `Memory` or `Driver`.

### The two byte limits

"`metadata_cap` and `body_cap` are separate inclusive `u32` byte limits, one pair for every get and put in a runtime. They are not ranges or bootstrap slot and window caps. Their sum sizes an entry buffer; spare bytes in one component cannot pay for the other. Zero admits only an empty component, not a partial object."

Either limit alone may be zero. Both at zero are refused at load as `EntryRoom`, naming `body_cap`, and one byte or more in either limit corrects it ([Fields](#fields)). A limit of one byte admits a component of one byte, so a service that expects only empty objects checks the lengths itself.

- "A get decided by excess ends `Failed` (6), status 11, with no bytes, lengths or allocation. A deciding peer ERROR names its endpoint; a local refusal of an oversized START does not." The owner holds an object against the limits its GET carries where it binds the object to the request, so in the ordinary case the refusal is the owner's reply and names the endpoint.
- "With admission open, a put above either client cap returns `Invalid` (2) and the entry without queueing or sending."
- "The store applies its own limits and layout. If its size refusal decides the put, `Failed` carries 11 and its endpoint. That attempt replaced nothing."

The driver's cases hold each of these over the simulated link (`crates/kestrike/src/net/driver_tests.rs`): two stored objects of (63, 193) and (64, 192) bytes read under limits of each split and of (64, 193); limits of (3, 0) and of (0, 4); and a put above a store's narrower limit, behind which a get reads the incumbent's exact bytes.

An extent is a unit of object storage on a deployed owner's block device. Until warm recovery can restore entries of more than one extent, a deployed owner on that device kind caches at most 253,952 bytes of metadata and body combined for one object, one extent's payload (`EXTENT_PAYLOAD` in `crates/kestrike/src/storage/geometry.rs`). Fitting the client's two separate limits does not guarantee that the owner can store an object. The two inclusive client limits still apply separately, and their sum still sizes the entry's buffer. The session does not advertise the owner's ceiling. Where the owner's size refusal decides an admitted put, the put still ends `Failed` with status 11 (`TooLarge`) and the deciding endpoint. The size sentence stands only while the one-extent limit stands; it adds no check of the sum at the client.

For a rollout that changes a split:

- "Check store fit and the start budget at the larger of each cap. Before writers switch, all readers must fit and decode both formats. For `(63,193)` and `(64,192)` use `(64,193)`."
- "Keep emitting the old format even when a reader widens, until all readers are ready. Never shrink a cap while old values need it."
- "Log the verb, split, put lengths and verdict. A reader's 11 is no reason to republish."

### The receive ring and the reserve

A configuration meets `ring + batch <= reserve < receive count`. Here `ring` is the started port's receive ring, `batch` is `clients[0].batch`, `reserve` is `dataplane.reserve`, and the receive count is the count of the `PacketReceive` pool.

- **The right half** is refused as `Config` naming `dataplane.reserve`, ahead of any native step.
- **The left half** is refused at the `Driver` stage, behind the reservation: the engine client reads the ring from the started port, and no field of `Config` states it. The native port asks for the largest power of two that is at most half the receive count, within the device's maximum, and the device may adjust the count.

The request driver's cases run over a simulated link whose ring is the link's own. Of such a scene: "The link's default ring and the scene's poll schedule are inputs. Passing this scene establishes neither the reserve needed at a started native port nor how many polls fit before a reply on the pair."

### Sizing a get: the window and the boxes

For each get, `W` is the smaller of the client's effective fetch window (`fetch.window` clamped to `1..=4096`) and the window of the session then active, fixed at the get's admission. The session window is the smaller of the windows the two ends advertise. A later session can change `W` for later gets, up to the client's own fetch window.

- `start` refuses a client whose `fetch.boxes` is below its own clamped fetch window, whatever the owner offers, and a receive pool whose data cap (the receive count less the reserve) is below `fetch.boxes`. Both refuse at `Driver`.
- A get reserves `W` receive boxes at admission, before its size is known, and keeps them until its engine request retires.
- "With `n` other gets each holding a window of `W` boxes and no other reservation, a get is admitted at once only where `(n+1)W` is at most the client's boxes, beside a free entry, a wire slot and a request place. The owner's binding, the room in the peer's share and in the owner's table, and a free device command are separate limits; admission is no promise of latency."
- A full window covers at most `8192 × W` new payload bytes, metadata plus body. The figure is a size, with no rate and no gain attached.
- A free `Handle` entry reserves no wire slot, no request place at the peer and no device read. An engine with no room refuses nothing at the handle: the request waits in its entry until a turn's engine call admits it, or until its deadline.
- After a get closes, each fragment lease still held by the engine's caller reserves a receive box until that caller drops the lease. The engine's caller here is the request driver. It copies each fragment into the entry's buffer and drops the lease before it takes the next, so no fragment lease outlives the turn that takes it, and the public `Handle` hands out none.
- The client's own identities for requests on the wire come from one board, which grants 2^48 − 1 of them (`GENERATION_LIMIT`) over the client's life. When they are spent, the engine refuses each get and put as request pressure, so the handle still accepts them and each ends unsent at its deadline. To the service this looks like pressure. The owner's status for a retired identity, 22 (`CounterExhausted`), is another thing and is not what the service sees here.

### Sizing a put: the source slots

One client's uploads share `N` source slots, with no reservation for a submitter. `N` is the count of source slots the one engine client receives at its build from the arena's `ReadResponse` pool: one for every `ReadResponse` buffer of `dataplane.pools`, up to the 65,536 that a frame's slot index names. `start` takes them at `Memory`. No field of `Config` states `N`: a service sets it only through the count of the `ReadResponse` pool. A hosted client puts, so it needs at least one usable source slot, and `Config` refuses an arena with no `ReadResponse` buffer of at least one fragment. The engine itself admits a client with no source slot, which can only read. A count of descriptors is no count of sources.

- For one put, the distinct DATA fragments sent and not yet receipted cannot exceed the smallest of `N`, the owner's put window, the negotiated session window and the object's fragment count. Other uploads, or slots the device still holds, can leave that put fewer.
- One upload can hold up to `N` supplied fragments in source slots, fragments at or above its current grant among them. The owner's READY permits copying into a free source slot; the grant gates sending, not copying.
- While one long put holds every source slot, the uploads together move at most a window's fragments in a grant round.
- If the owner admits concurrent puts from your client and an upload served ahead needs more slots than are free, allow for its last copy in your put's deadline: admission reserves no source slot, call order does not choose copy order, and expiry leaves publication uncertain. Where separate objects serve, put one piece at a time, each with its own outcome and at most N fragments counting metadata and body; N is the number of source slots in your client's one uploading engine for that peer, not a configuration field, and slots the device still holds can leave fewer.
- With the source slots at or above the fragments of all puts that can stand at once, counted together and allowing for slots the device still holds, no put waits for another's copy.
- At a share of one put per peer, serialize your client's puts to that owner across its threads: if the owner refuses the second put at that cap and its reply decides the put before its deadline, `Failed` with status 7 means that attempt did not publish, not that a fresh put will succeed.
- Every datagram of one put leaves from the one source port its request's wire slot selects.

### The polling thread's periods

Between two turns the polling thread waits on the table's lock. A submit, a cancel and a stop wake it at once. Otherwise it wakes no later than the earliest of three times:

1. the time the driver's turn returned;
2. while a request is outstanding, the turn's time plus the smaller of `OUTSTANDING_PERIOD_US`, 100 microseconds, and `idle_sleep_us`;
3. while it holds no request, the turn's time plus `idle_sleep_us`.

The driver's returned time is a hint and no bound on the sleep. A request that waits for local buffer capacity, a receive box or a source slot the device has yet to return, is offered again by a later turn, and nothing wakes the driver for it. So the thread never sleeps to the returned time alone.

While a request is outstanding the thread wakes for local work, or by the earlier of the driver's hint and its own period, and by design never later than the earliest outstanding deadline, which the driver's hint includes. No readiness signal tells the thread that the device holds a datagram, so a reply waits for the next turn, and `OUTSTANDING_PERIOD_US` bounds the sleep the thread asks for ahead of that turn, not the wait itself: a turn's own work, a recovery of the port and the system's scheduling stand between two turns as well. The runtime's own thread turns at its timed wait and promises no bound between two turns: the operating system schedules it, and no scheduling is promised. A service that starves the polling thread pays in repeated frames and not in wrong results: an owner whose retry interval passes before the client's next turn sends again what was not lost, and the get still ends as a clean hit where a turn reads the reply ahead of the get's deadline.

The engine expires gets ahead of reading a turn's receive batch. So a get whose reply is receivable just ahead of its deadline can end by that reply on one schedule of turns and `Expired` on another. `Expired` does not show that the peer failed to answer: an expiry does not prove that the owner was silent.

An idle runtime still services its device. Every turn of the client calls the transport's reclaim, which services the port. The port's periodic check, its timers and its reset-cause counters, runs on the first service and on every 64th after it (`CAUSE_TURNS`). An idle driver may return no time, so with no request live the wait is bound by `idle_sleep_us` alone. For a wanted spacing `T` of the check, budget the gap `G` between turns so that `64 × G` is at most `T`: gaps of 5 ms space the check 320 ms apart, and gaps of 20 ms space it 1.28 s apart. A sleep's argument promises no cadence.

Zero is the product's value of `idle_sleep_us`, and no default: the service writes the field. At zero the polling thread holds one core and never sleeps, and the product's latency is measured in that form. A value above zero costs three things. A request that finds the runtime idle waits for one wake of the sleeping thread ahead of its first turn, whatever the value, since a submit signals the thread. While the thread holds a request it asks its timed wait for no more than the smaller of `OUTSTANDING_PERIOD_US` and the value, so that sleep adds up to that much to the time a reply waits to be read, beside the kernel's timer slack. It is a limit on the sleep and no bound on a reply's latency: a turn's own work, the batches received ahead of the reply, a recovery of the port and the system's scheduling add to it. And the value itself is the longest sleep an idle runtime asks for between two services of its device.

### The polling thread's CPU

The polling thread runs on one CPU for the runtime's life. The bring-up reads the CPU the thread is on once, ahead of the arena's stage, and the environment's stage names that one core to the native environment, as its core list and as its main core. The environment's initialization binds its calling thread to that core: behind that stage the polling thread's allowed CPUs are that core alone, whatever they were ahead of it. `Config` has no field for the core. The CPU read is the one the operating system had the new thread on, among the CPUs the thread was allowed, which a thread takes from the thread that called `start`. Where those hold a CPU at or above the native environment's limit on a core's number, the start first binds the thread to one CPU below that limit, the one it runs on or else the lowest it is allowed, and that is the CPU read; the program `kestrike-client` places its polling thread the same way. At an `idle_sleep_us` of zero the polling thread holds that core whole.

## The handle's calls

```rust
impl Handle {                       // Send + Sync + Clone
    pub fn now_us(&self) -> u64;
    pub fn get(&self, key: [u8; 32], intended_us: u64, deadline_us: u64) -> Result<Submitted, Refused>;
    pub fn invalidate(&self, key: [u8; 32], low: u64, high: u64, intended_us: u64, deadline_us: u64) -> Result<Submitted, Refused>;
    pub fn lend(&self) -> Result<Lent, Refused>;
    pub fn take(&self, ticket: Ticket) -> Taken;
    pub fn wait(&self, ticket: Ticket) -> Taken;
    pub fn cancel(&self, ticket: Ticket) -> bool;
    pub fn counters(&self) -> Counters;
    pub fn peers(&self, rows: &mut [PeerRow]) -> usize;
}
impl Lent {
    pub fn write(&mut self, bytes: &[u8]) -> bool;
    pub fn written(&self) -> usize;
    pub fn put(self, key: [u8; 32], version: u64, metadata_len: u32, body_len: u32, ttl_ms: u32, intended_us: u64, deadline_us: u64) -> Result<Submitted, Refused>;
}
```

A `Handle` is `Send`, `Sync` and `Clone`; a `Lent` and a `Completion` move between threads. A call waits for the table's lock alone, whose sections are bounded; `counters` also takes the lock of the polling thread's last report, and holds it while it builds its record, and `peers` takes that lock alone, for one copy. A `take` of a request that has no terminal, ahead of its deadline, answers `Pending` and waits for no lock. `wait` alone blocks, and no longer than its request's deadline. `get`, `invalidate` and `put` return `Submitted { ticket, attempted_us }` or `Refused { cause, attempted_us }`.

### The clock and a deadline

`now_us` reads the runtime's one monotonic clock, in microseconds. The clock starts at the runtime's start and reads zero there. A deadline is an absolute instant on that clock. Form it by a checked addition of a positive wait to this runtime's `now_us()`. It is never read off another clock, and it is never a duration alone. The handle checks a deadline from below alone: one not after the call is refused `Invalid`, and it checks no upper bound.

`intended_us` is the caller's own instant. The runtime carries it to the completion unread and keeps it in no order.

### `get` and `invalidate`

`get` asks for the key's object with the configuration's caps. `invalidate` asks the owner to invalidate the key's cache versions `low..=high`. Each takes a free entry and queues the request for the polling thread.

### `lend`, `Lent::write` and `put`

`lend` reserves one entry and lends its buffer for writing, with no ticket. The loan reserves an entry and names no key: it grants no ticket and no claim on a key, and it starts no fill that a get can join. The put's `attempted_us` is its `lend`'s.

A `Lent` is written through `Lent::write` alone. Each call copies the caller's bytes into the entry's one buffer, contiguous from its start, metadata first and then the body, behind what this loan already wrote. It returns false, with nothing copied, where the bytes pass the room left of `metadata_cap + body_cap`. The runtime counts the bytes written so, from zero on every loan, whatever an earlier loan left in the buffer; `written` reads the count. The `Lent` hands out no slice and no pointer, so no byte reaches the buffer unseen. The copy runs outside the lock.

`put` consumes the `Lent` and submits the bytes written on this loan for `key` at cache `version`, to live `ttl_ms` milliseconds. Its three numbers stand in this order: the metadata's length, the body's length, the time to live. The two lengths sum to exactly the bytes written on the loan, which `Lent::written` reads ahead of the put. A put whose lengths sum to more than that count, or to fewer, is refused `Invalid`, and a refused put loses the bytes of its loan. One swap the check cannot see: `metadata_len` and `body_len` traded keep the sum and are not refused, and closing that would take a change of the put's signature. A `Lent` dropped unused returns its entry.

### Refusals

| No. | Cause | When |
| --- | --- | --- |
| 1 | `Busy` | The table holds no free entry. `Counters::busy` counts it. |
| 2 | `Invalid` | A deadline not after the call; `low > high`; a put's length above its cap; a zero time to live; a put whose declared lengths, summed by a checked addition, differ from the bytes written on this loan, above them or below them. |
| 3 | `Stopped` | Admission is closed: the runtime's stop began, or its polling thread unwound. A `put` through a `Lent` taken ahead of that is refused so too. The refusal says that this call was not admitted and nothing of the port: a turn under way when admission closed can still send, and the port's stop is proven only where the stop's report says so. |
| 4 | reserved | The number is kept for a containment. This runtime answers no call with it. |

A closed runtime answers `Stopped` first. A `get` or an `invalidate` then answers `Busy` ahead of `Invalid`, since it takes its entry first. A `put` holds its entry already and answers `Invalid`.

`Busy` is the answer to a full table whatever filled it: gets, loans, puts, completions nobody took, or purges. The table keeps no entry in reserve for any kind of request ([What bounds the entries under purges](#what-bounds-the-entries-under-purges)).

A refusal starts no request and issues no ticket. It changes nothing but the count of `Busy` refusals. Retry `Invalid` with a new deadline only for a request whose shape is known to be valid. On a refused `put` the entry returns to the table, and the bytes the caller wrote into the loan are gone with it: the next loan counts from zero. A refusal's `attempted_us` is the call's own entry, for a put its `lend`'s. The caller holds the operation's identity and keeps the first `attempted_us` across busy tries.

## Tickets

`Ticket { entry: u32, generation: u64 }` names one request: its entry and the entry's generation at the submit. `take` reads without waiting, `wait` blocks until the terminal or the deadline, and `cancel` gives the request up.

| Ticket's state | `take` | `wait` | `cancel` |
| --- | --- | --- | --- |
| Pending | `Pending`; at or after the deadline it writes the request's terminal and returns it: `Expired`, or `NotStarted` for a put that still waits in its entry | Blocks until the terminal or the deadline, then as `take`; it never answers `Pending` | True; the request ends once, unread |
| Published | `Done(Completion)`: the completion leaves the table, once | The same | True; the completion is discarded, a cancelled put's among them |
| Taken, cancelled, or of another generation | `Gone` | `Gone` | False |

Behind a stop the same rows hold, a pending request being ended first.

`wait` does not spin ahead of its sleep. A ticket whose completion is already published returns at once, with no sleep. Otherwise the caller's thread sleeps until the completion or the deadline and is woken there, so a completion it slept for costs one wake of the caller's thread. A wait can also be woken by a signal that an earlier request of its entry left behind, and by more than one; each time it reads its own request again, and it sleeps again only while that request is pending ahead of its deadline. A caller held to the product's latency polls `take`.

Neither `Submitted` nor `admitted_us` orders effects across tickets. A service waits for a read's completion before it submits a purge that depends on that read, and for `Acknowledged` before it submits a read that depends on the removal.

A ticket is kept until `take` or `wait` returns `Done` for it, or until `cancel` is called. A ticket let go does neither, so its entry stays occupied until the table is destroyed, and a service that loses every ticket reads `Busy` on an idle runtime.

An unread completion stays readable through any handle of the runtime, one obtained later too. The table is discarded once the `Runtime`, every handle, every `Lent` and every `Completion` are gone: each of them keeps the whole table, every entry's buffer with it, and not its own entry alone. The stop's release frees what the start acquired; the table is process heap and stays with its last holder. An entry is used again once its completion or its `Lent` was dropped, or its cancelled request ended, and the engine's request retired. Free entries are lent in the order they were freed; only the loan that a refused submit returns is lent first again. Each request an entry takes behind a ticketed one bears the next generation, so no ticket reads another request's completion. At its last generation an entry is retired and takes no further request.

An entry's first generation is 1. "No issued ticket is all zero. Taking or waiting on it returns `Gone`; cancelling it returns false. No real request changes. The pair names no request, validates no other value, proves no runtime identity and marks no absent field."

A ticket is valid with the runtime that issued it alone, and the runtime does not enforce that. The handle tells no issuer and looks a ticket up by its entry and generation alone. Every table starts at generation 1, so the first tickets of any two runs are equal pairs, and a carried ticket matches as a rule, not by chance. `take` and `wait` then hand over that request's completion, another key's bytes among them, and its rightful ticket then reads `Gone`; `cancel` ends it unread. The runtime neither detects nor refuses it, and `Gone` is certain only where the generations differ. A service that names requests outside the owning process gives them names of its own, bound to its run, and keeps the ticket inside: a ticket is not restored behind a restart and not passed to another process.

### Cancel

`cancel` returns true where this call cancelled the request. No `take` follows it: the ticket reads `Gone`.

- "A cancel gives up interest in a request; it reserves no place for a replacement at the peer, and a fresh get can read pressure while the owner still drains the cancelled one."
- A successful cancel discards this ticket's answer and does not confirm that the owner stopped the put; the cancelled put may still publish or have published; a service that must learn the outcome keeps the ticket to its deadline and does not cancel; there is no final take behind a discard, also where the owner answers; the count of late results rises when a cancelled put's answer arrives, which is no fault.
- The polling thread acts on the cancel in its next turn. A cancelled get or invalidate ends there; an invalidate that was sent may have applied. A put the engine has not admitted never starts. For a put the engine holds, the engine sends a PUT CANCEL only where it has not settled the put and a send call was offered a frame of it, and the put then ends inside the engine as the owner's reply settles it, or unsettled.

## Completions

`Taken::Done(Completion)` hands the caller the request's one completion. It holds its entry, and for a complete get the entry's buffer with the object's bytes, until it drops. Its accessors: `outcome()`, `status()`, `endpoint()`, `bytes()`, `metadata_len()`, `body_len()`, `allocation()`, `intended_us()`, `attempted_us()`, `admitted_us()`, `decided_us()`, `end_us()`.

### Outcomes

| No. | Outcome | Of | Written when | The caller knows |
| --- | --- | --- | --- | --- |
| 1 | `Complete` | get | Every fragment arrived whole | The bytes, both lengths, and the allocation where the driver observed it |
| 2 | `Missing` | get | The owner's reply returned no live object for the key: its lookup missed, or it withheld the hit | No object was returned, which proves neither absence nor deletion ([`Missing`](#missing)). A miss elects no reader of the origin |
| 3 | `Published` | put | The owner published this attempt | Published |
| 4 | `Acknowledged` | invalidate | The INVALIDATED that names the request, its key and its interval, under its session | Applied at the cache |
| 5 | `NotStarted` | put | No send call was offered a frame of it | Not published |
| 6 | `Failed` | all | Get: the engine's failure with its status, any copied prefix discarded. Put: the owner settled that this attempt did not publish. Invalidate: sent and still pending in the turn in which the driver sees a later session become active | Get: no byte. Put: not published. Invalidate: it may have applied |
| 7 | `Pressure` | get | The owner refused under pressure before the engine handed out any byte | Refused; a fresh get may be submitted later |
| 8 | `Unknown` | put | A frame may have reached the owner, and no reply settled the attempt | It may be published; the runtime never sends it again |
| 9 | `OwnerUnavailable` | all | The engine's admission refused it unsent, for no session or no route that admits the session's tenure; or it was offered to no owner, since the owner's READY named another shard than the slot declares | No send call reported a frame of it taken |
| 10 | `Expired` | all | The deadline, ahead of any published engine result, but a put that still waited in its entry, or that the engine never admitted where the polling thread's turn wrote the terminal first, which ends `NotStarted` | Get: no byte. Put, invalidate: it may have applied |
| 11 | `Cancelled` | get, invalidate | The driver's ending of a cancelled get or invalidate | The handle's `cancel` discards the answer, so no completion read through a handle carries it. A cancelled put ends in a put's outcome |
| 12 | `Stopped` | all | The stop, for a request that had no terminal, but a put that still waited in its entry, which ends `NotStarted` | A put the engine admitted, or whose admission is not known, may be published; an invalidate may have applied |
| 13 | reserved | | The number is kept for a containment | |

An object with no byte is a hit: it ends `Complete` with zero bytes, both lengths zero and no allocation, and never `Missing`. A partial get gives no byte.

A frame that the port set aside as one its device may have taken is reported to the driver as taken. So an invalidate whose INVALIDATE met such a post is admitted and is not offered again: it ends as a sent invalidate does, by the owner's reply or at its deadline where none comes, and `OwnerUnavailable` is not its outcome.

Outcome numbers and wire status numbers are two lists. Outcome 3 is `Published` and status 3 is `Contended`. Outcome 7 is `Pressure` and status 7 is `RequestPressure`. Outcome 9 `OwnerUnavailable` says no send was reported taken, and status 19 `OwnerUnavailable` is a reason of a failed request. Outcome 10 `Expired` is the caller's deadline, and status 2 `Expired` is an object whose life has passed.

### Status and endpoint

`status()` is `Option<u16>` and `endpoint()` is `Option<u32>`. `take` and `wait` pass both through as the driver's terminal gives them.

- "the status is the engine's retained reason, which can be local; the endpoint names a retained deciding peer, and its absence does not mean silence."
- "a status is the engine's retained reason and can be local, as on a failed get with no endpoint, and a failed put's status is the owner's."
- Only a get that ends `Pressure` or `Failed` and a put that ends `Failed` carry a status. A `Missing` get carries none, whichever status the owner gave. An `Unknown` put carries neither a status nor an endpoint, also where the owner's own reply said it could not tell, and its publication is unresolved.
- Absence is `None` and never the number 0. It means that the driver did not observe the fact, never that the owner gave no status or sent no reply. A reader infers nothing from an absent endpoint.
- The endpoint is present where a reply of the owner decided the request: a `Complete` or `Missing` get, a `Pressure` get, a get the owner's own error failed, an object above the get's limits among them, a `Published` or `Failed` put, an `Acknowledged` invalidate. It is absent where the deadline, a cancel, an admission refusal, the stop or the engine itself decided: a spent retry ladder, an ended session, a route that stopped admitting the session, an oversized START that the client itself refused.

| Status | Name | Where this guide names it |
| --- | --- | --- |
| 1, 2 | `Missing`, `Expired` | A get ends `Missing` under either; a put whose life passed before its publication ends `Failed` with 2 |
| 3 | `Contended` | A failed put; a get refused under pressure |
| 5 | `ObjectPressure` | A failed put; a get refused under pressure |
| 7 | `RequestPressure` | A failed put; a get refused under pressure |
| 11 | `TooLarge` | A get whose object is above either byte limit; a put the store refused for size |
| 16 | `IntegrityError` | A failed get that ends with the integrity status; its caller refills it as for a miss |
| 17, 18 | `TimedOut`, `Cancelled` | 17: a get the owner ended at its own longest wait. Both: the statuses a settled give-up of a put can carry, which is stated ahead of its code |
| 19 | `OwnerUnavailable` | A get whose retry ladder ran out unanswered |
| 20 | `SessionMismatch` | A get whose session ended |
| 22 | `CounterExhausted` | The owner's status for a retired wire identity |
| 26 | `PermissionDenied` | A put by a principal that may not change |
| 27 | `AttemptExhausted` | A put on an index shard whose fill serials are spent |

### Allocation

`allocation()` is the manifest's allocation of a `Complete` get, where the driver observed it.

- "Compare two present `Complete` allocations only if both gets name one endpoint and you know its owner served both without restarting. Equal allocations there name one object and its bytes."
- "Another endpoint or a restarted owner may reuse the number for different bytes, warm or cold on the same or another volume. The completion proves neither continuity nor freshness."
- "An empty hit has no observed allocation. Absence equals nothing; unequal allocations say nothing about bytes." The Rust interface uses `Option`.
- "Without known continuity compare both lengths and the bytes, a collision-resistant digest over both lengths and the bytes, or a version in your metadata that every writer binds to one byte string. The comparison saves no read, transfer or copy."

### Instants

| Accessor | What it gives |
| --- | --- |
| `intended_us()` | The caller's own instant, as the submit gave it |
| `attempted_us()` | The entry of the submitting call, for a put its `lend`'s |
| `admitted_us()` | `Option<u64>`: the time of the turn whose engine call admitted the request |
| `decided_us()` | The time of the deciding turn, or the clock read of the `wait`, the `take`, the stop or the turn's first section that wrote the terminal; never the deadline |
| `end_us()` | The clock read behind the deciding turn; equal to `decided_us()` where a `wait`, a `take`, the stop or a turn's first section wrote the terminal |

- Where present, `attempted_us <= admitted_us <= decided_us <= end_us`. `intended_us` stands in no order.
- A terminal is written once, under the lock, by whoever comes first, and it stays: the polling thread at the end of the deciding turn; the polling thread at the start of a turn, for a request still queued at or past its deadline, which ends unsent, as `Expired` or, for a put, as `NotStarted`; a `wait` or a `take` at or after the deadline; the stop. The last three stamp both instants with one clock read of their own. A later engine result is dropped and, where a reply of the owner decided it, counted in `late_results`.
- "Where present, `admitted_us` is the time the client's engine admitted the request: not its first send, not the owner's admission and not the start of device work. Absent means unknown, never that there was none." It is absent where the terminal came ahead of the polling thread's publication of the admission, and also where the engine never admitted the request.
- A request still in its entry at its deadline never starts. A put the owner settled is decided in the turn that reads the owner's result; an `Unknown` put in the local turn that finds its retries spent or its session ended.

### Buffers and copies

- Each entry owns one heap buffer of the metadata cap plus the body cap, allocated at the start. No request allocates, and no engine lease leaves the polling thread.
- A buffer moves with its request: it stands in its entry, with a `Lent`, with the polling thread, or in a `Completion`. No call copies an object byte under the lock. A dropped `Lent` and a dropped `Completion` each return their entry once, in their drop.
- A get costs one copy: the polling thread copies each fragment from its receive box into the entry's buffer, and `bytes()` reads that buffer in place, metadata then body.
- Where a get ends without an object after it copied a fragment, the polling thread also zeros the buffer through the end of that object: the object's metadata and body, not the copied prefix alone, and no room beyond the object. A partial get still gives no byte. A replacing READY can cause several such clears in one turn, and no time budget bounds the clear.
- A put publishes exactly the bytes written on its loan, which stand in the entry's one preallocated buffer from its start and need not fill it. A put costs one copy through the `Lent`'s write call, two where the caller's bytes stand elsewhere. The polling thread then copies each fragment from the entry's buffer into a source slot that the device reads.
- A completion gives what the wire carries, under the engine's names, with three exceptions: the allocation of an object with no byte, which the driver does not observe; the status of a `Missing` get; and the status and the endpoint of an `Unknown` put.

### Timely hits

"A `Complete` stays readable once. A service counts a timely hit only where the caller took exact bytes ahead of the request's original deadline; a completion decided in time and taken late is none."

## Gets

A completed get gives the object's bytes and both lengths, and the manifest's allocation where the driver observed it. It gives neither the object's cache version nor how long the owner will still serve it: a get reports no remaining life and returns no token of the source's view. A service that keeps the bytes sets its own bound on their reuse.

### `Missing`

- `Missing` returns no object and elects no reader of the origin; a caller that reads its origin coordinates those reads itself ([A service's own reads of the origin](#a-services-own-reads-of-the-origin)).
- A get that finds a fill of the key whose upload is granted and ready, or a publication of the key that is still mapped, joins it and is no miss. So "elects no reader" speaks of a get ahead of any such fill.
- What may happen: two gets of one key ahead of any fill may each get a ticket and each end `Missing`; where the local table is full, a get is refused as `Busy` instead.
- "A get may read a live incumbent, miss on one that has expired but is still mapped, or join a fill once absence is proved; `Missing` does not say that nobody is refreshing the key."
- "Joining shares a producer, not its bytes, its device read or its success: each joined reader makes its own read under its own deadline and caps. A service that wants one cache read for several callers groups them before the get and hands out the bytes, not the ticket, which is taken once."
- "A miss must fund the scan of its shard's whole fill table and the join beside its own work; where the budget does not, no get can join a fill, and raising the follower caps changes nothing." The budget is the owner's work allowance for one lookup.
- "No live object returned; an otherwise serving owner may withhold this hit. It skips lookup while it withholds. Both a lookup miss and a withheld hit give `Missing` (2), the endpoint and no status."
- "A fill is optional; bound it. It can end `Published` while gets still miss. Old bytes can serve again once the withhold ends."
- "A miss proves neither absence nor deletion. Only `Acknowledged` on the named invalidate confirms the purge." The receipt confirms the removal that the first hold of that key and interval made; an invalidate that matches one still held removes nothing anew.

### A get that joined a fill

"A follower can miss after an untyped departure, expiry or loss of its read right. Publication lets it try its own read. Its own admission and wait come first."

- "If the owner's reply decides the get, the producer's timeout, device error, unavailable, clock unavailable or closed status can give `Failed` (6). Its pressure or contention can give `Pressure` (7); pressure can also be the reader's own."
- "The endpoint says who answered, not whose work failed. A peer's 17 does not distinguish a producer timeout from the owner's maximum wait."
- "Caller expiry, cancel, session end and silence are distinct from inheritance. Do not fail over or infer a reader device error from this status."
- "No later get joins that ended fill. A fresh get can hit, join a newer fill or miss. The runtime does not resubmit. Bound fresh gets; none guarantees success." That ended fill is one that failed or ended with no result; a fill that ended published can still be joined by a later get whose lookup missed, while its object is the key's mapping.
- "An owner that stops a fill can answer its follower with status 19 while still serving hits."

Two of the driver's cases hold a get parked behind an upload that stays one fragment short (`crates/kestrike/src/net/driver_tests.rs`): where the producer's wait of 40 milliseconds ends the fill, the reader, whose own wait is 30 seconds, ends `Failed` with status 17 and the endpoint, far ahead of its deadline; where the reader's deadline comes first, it ends `Expired` with no status and no endpoint. Neither returns a byte.

### `Pressure`

- "a get can end in pressure with its owner's status while the session is healthy; the caller may submit a fresh get later". Pressure on a get is a specified result and no guaranteed depth.
- A get can end in pressure in a wire slot the owner still holds for a cancelled or expired get, for another key too: the client can use a wire slot again before the owner releases it, on a healthy session with room in the share the owner gives that peer. The get then ends `Pressure` with status 7, the owner's endpoint and no bytes. This is one way to pressure and not the only one. The runtime does not resubmit the get; a fresh get need not take another slot, and no request depth is free of pressure by rule.
- A session's negotiated slots cap what is sent. They are no credits of the owner's share for one peer, and records that still drain count against that share.
- Outcome 7 belongs only to a get that the owner refuses under pressure before the engine hands out any byte, never to a put. A get refused behind copied fragments ends `Failed` with that status and gives no byte.

### A get that ends `Failed`

A failed get returns no bytes. Its status is the engine's retained reason, and its endpoint is present only where the owner's own error decided it.

- A get that was sent can end `Failed` with status 19 (`OwnerUnavailable`) or status 20 (`SessionMismatch`) ahead of its deadline while its owner lives. In the first case the get's retries were spent with no answer of the owner between them. In the second a new session replaced the one the get went out on, the session's send sequence was spent, or the route stopped admitting its tenure. A service treats either as a miss and reads neither status as the owner's health.
- **The retry ladder** is the time after which an owner counts as silent. The client sends the GET, waits `fetch.retry_us`, and resends at most `fetch.attempts` times; each wait is double the one before, for the first 3 doublings (`RETRY_DOUBLINGS`). A START, a DATA fragment that moves the receipt base or a grant advance restarts the count, and so does, ahead of the START, the owner's answer that it holds the get parked; any other fragment the window holds restarts the wait and leaves the count. A full ladder with no such progress and no such answer, the wait behind the last resend included, ends the get `Failed` with status 19 and no endpoint.
- **The ladder's two values are held to the engine's low ends.** `start` calls the engine's own check of them (`FetchConfig::check_ladder`) ahead of any native step and refuses a retry time under `FetchConfig::MIN_RETRY_US` as `Config` naming `clients.fetch.retry_us`, and a count of resends under `FetchConfig::MIN_ATTEMPTS` as `Config` naming `clients.fetch.attempts`. The check sets no upper end: the request's deadline bounds every ladder. The engine states the two values a product ships as `FetchConfig::DEFAULT_RETRY_US` and `FetchConfig::DEFAULT_ATTEMPTS`; `Config` holds the engine's `ClientConfig` as a value and has no default of its own.
- An object above `metadata_cap` or `body_cap` ends the get `Failed` with status 11 (`TooLarge`) and no bytes, lengths or allocation; the owner's refusal names its endpoint, and the client's own refusal of an oversized START names none ([The two byte limits](#the-two-byte-limits)).
- A get that ends `Failed` with the integrity status, 16 (`IntegrityError`), is refilled by its caller as for a miss. That is the caller's act: the handle does nothing of its own for it and promises nothing more.

**A get parked behind a fill.** The engine this runtime turns holds a get parked behind a fill by the rules below: its owner answers the GET frames of a parked get, and its client restarts the count of unanswered resends on such an answer.

- A get can park only behind an already open fill of the same key. On absence, an owner with joins off answers `Missing` at once. Until it ends, a parked get holds its entry, its session slot, one request place in the owner's share for that peer and one follower place.
- At the fill's end the get reads the object (`Complete` with the bytes on success), receives the producer's failure with its status, or ends `Missing`. Parking does not promise publication.
- At the owner's longest wait, counted from admission, the get ends `Failed` with the owner's timed-out status (17) and its endpoint. A still-pending get ends `Expired` at the caller's deadline, is discarded unread on the caller's cancel, or ends `Failed` if its session ends.
- While the follower is live, the owner answers each GET frame it takes for that request, first or duplicate, at most once and never on a timer. A delivered, authenticated answer for that request, key and session resets only this get's count of unanswered resends. It does not shorten the next resend interval or extend either wait bound.
- Only a full ladder with no such answer ends the parked get `Failed` with the status of an owner that does not answer (19) and no endpoint. The ladder includes the wait after the last resend. So the ladder says that an owner is silent, apart from how long a parked get waits.
- A parked wait is bound by the caller's deadline, by the owner's longest wait, and by the owner's three follower caps: the total, the count for one peer and the count for one fill. The client's two ladder values are `fetch.retry_us` and `fetch.attempts`.

## Puts

The engine begins each put with the owner once. Neither the driver nor the handle sends a put again by itself; the engine's resends of frames inside one upload are another thing.

### A put's life

`ttl_ms` is the object's life. Every positive life is accepted, and a life of zero alone is refused, as `Invalid`. A put's life counts from the owner's reservation, not from the call or the lend:

- "the end is the owner's storage-clock sample at the first accepted PREPARE plus the life, rounded down to a whole second, so the life is a ceiling from that sample, the object can end up to one second sooner, and a life under one second may have no instant at which it can be published."
- A put with a positive life may end `Failed` with the owner's status 2 (`Expired`): its life had passed, and the object was not published. That is apart from the caller's expiry, outcome 10, behind which the object may be published. The first holds "only where the owner's reply writes the terminal; a deadline, a cancel or a stop that comes first writes its own."
- "The words promise no ceiling counted from the call or the lend and state no bound on the excess beyond this: it lies within the put's deadline."

### How a put ends

A put ends `Published` or `Failed` where the owner's result settles it ahead of the deadline, `NotStarted` where no send call was offered a frame of it, `Unknown` where a frame may have reached the owner and no reply settled it, `Expired` at its deadline, `OwnerUnavailable` where admission refused it unsent, and `Stopped` at the stop. `NotStarted` still means the runtime offered no frame of the put to a send call. No outcome name, number or reserved value changes.

"A put ends `NotStarted` (5) if the deadline writer or a proven stop finds it queued in its entry." The deadline writer is a `take` or a `wait` at or after the deadline, or the turn that finds the put still queued there. "If its deadline wins, even an unhanded engine-held put gets `Expired` (10). After handoff, `take` or `wait` first at deadline gives 10; proven stop first gives `Stopped` (12). Neither proves an offer. Containment stays 13; hosted cancel discards the answer." A put the polling thread has taken has two writers at its deadline, and either can come first: a `take` or a `wait` at or after the deadline writes `Expired`, and the polling thread's turn that finds the deadline writes the request driver's ending: `NotStarted` where the engine never admitted the put, so no frame of it was offered, and `Expired` otherwise, whether or not a frame of the put was offered. The table does not learn at a deadline that the engine never admitted a put, so a service treats each expired put as possibly published.

So the two orders can read differently at one deadline, for a put the engine never admitted: `NotStarted` where the turn wrote the terminal first, `Expired` where the caller's `take` or `wait` did. `Expired` still proves neither an offer nor its absence.

"`NotStarted` says not published. It can arrive at or after your deadline and says nothing of room now. Writing again is a fresh decision of the service, with its own deadline." "`NotStarted` means no frame was offered to a send call. A missing `admitted_us` does not prove that."

In this engine, an upload that has offered a frame can spend its retries and report `Unknown` without asking the owner for settlement.

**Stated ahead of its code.** A later change of the engine seeks settlement of that same put within the caller's deadline, before it reports `Unknown`. It starts no fresh write to settle the old one, and no fixed round-trip bound holds for settlement. With that change, if settlement runs out unanswered before the deadline, the put ends `Unknown` in that turn, not `Failed` or `NotStarted`. If a timely reply confirms that the runtime's PUT CANCEL ended the live put, `Failed` carries the owner's status and endpoint. PUT CANCEL allows `TimedOut` (17) or `Cancelled` (18); there the status describes the runtime's give-up, not a cancel by the caller. The engine's settlement does not discard the caller's ticket. None of this is the behaviour of the engine this runtime turns.

### A put that ends `Failed`

"`Failed` means the owner settled that this attempt did not publish. The completion carries the deciding endpoint and the owner's wire status. The status names the refusal class. A caller may submit a fresh PUT later, but that is a new write. The status alone does not say to retry or predict when, if ever, a new PUT will succeed."

- "Did not publish" belongs to a put alone. A failed get returns no bytes. A failed invalidate may have applied.
- Not every refusal the owner sends ends `Failed`. The driver returns `Failed` for a put only if it reads the result of a matching, conclusive PUT ERROR before the deadline. If the deadline wins while the engine holds the refusal, the driver returns `Expired` and counts the late result. A lost reply can leave the put `Unknown` or `Expired`.
- Local pressure when the driver offers a put to the engine leaves it waiting in its entry without a completion. When the owner's `RequestPressure` reply decides the put, the driver returns `Failed` with status 7. Outcome 7 (`Pressure`) is never a put's.

| Wire status | Examples of causes with that status |
| --- | --- |
| 3 `Contended` | A busy gate, a spent work budget, a volume starting up, a superseded attempt, an invalidate covering the version, or a saturated coverage page that excludes every version of the key |
| 5 `ObjectPressure` | A suffix log that refuses publication, a full key chain, or a terminal shard |

- These are examples and no diagnosis. Each number groups causes a fresh put can clear with causes it cannot, and the number does not tell the caller which it faces.
- The service bounds fresh puts by count or time. On status 3 a retry sends the same bytes under the same version, with a pause between tries. A higher version goes only with bytes read from a newer snapshot of the source, never with the bytes of the refused put ([A service's own reads of the origin](#a-services-own-reads-of-the-origin)). If those tries reach the bound, it stops putting the key, serves from origin, and counts and reports the refusal.
- The service orders each fresh put for the key, a retry included, with the writes from all its writers. Neither the driver nor the handle keeps a refused BEGIN for another offer or resubmits a put on its own.
- Status 26 (`PermissionDenied`) is the owner's status for a principal that may not change objects ([Permission](#permission-to-change-is-not-session-health)).
- Status 27 (`AttemptExhausted`) is about a storage index shard, not about the named key. Once it comes, no key that the owner places on that index shard can start a new fill in that storage instance. Gets and invalidates still work.

### `Unknown` and `Expired`

> A frame may have reached the owner. The attempt may still be held; it may have published. This outcome confirms neither publication nor its absence. The runtime will not start the write again.

> The owner may still hold this attempt. A fresh put can fail on the peer's share or on the key; it is not a query of the first put.

- When the upload retry budget is shorter than a placement or priming wait, a put can end `Unknown` with a live owner. This can happen on a lossless link. `Unknown` does not prove that the owner is dead. `Expired` on a put says nothing of what its owner settled.
- A nonempty put can end `Unknown` even if the client never sent all the fragments the owner needs to publish it. A prepared empty put can publish without DATA.
- `Unknown` carries no status or endpoint, even when the owner answers that it has no evidence of the outcome.
- Do not read `Unknown` as permission to retry blindly. The service orders a fresh put with the key's other writers. A get completion carries no cache version, so a get does not tell which write it read.
- "This attempt may have published; the runtime never restarts it, and a new submit is a new write, not a receipt lookup or conditional replace."

### A put whose client has gone

The owner keeps no clock on a put's client frames. A put whose client has gone, by a stop, a crash or a link that stays dark, can remain held at the owner until the deadline its BEGIN named, capped by the owner's longest wait counted from the put's admission, or until that principal's next session confirms and retires the old session's requests.

- Meanwhile the owner can refuse a fresh put from this client, on that peer's share of puts; one for the key from any client, on the key's open attempt; or one from any client once the owner's total of puts is full. A fresh put is a new write and no query of the first.
- The product's longest wait and the service's put deadline are unspecified until named: this guide states no value for either.
- `Expired` on a put says nothing of what its owner settled, and `Unknown` is not read as a release of what the owner holds.

### What `Published` confirms

"`Published` confirms visibility in the replying owner's current run, not durability or continued residency. After a crash and restart or host loss and takeover, a get can miss. Without a later write, `Complete` may give the replacement or an earlier publication of that key that recovery retained: unexpired, not live-only and outside fenced coverage. Other endings keep their own meanings. Exact bytes do not identify the last put. Carry your own version in metadata; a get returns no cache version."

### A new submit is a new write

"a new submit is a new write and no conditional replace; a service orders its fills across its writers; only a receipt that names a request acknowledges it, so a service shares one logical purge before it submits." These sentences say what may happen, not what must.

Two recipes for a value that changes:

- **A key for each value.** "Use a key per value first. Stop reading the old key; the new one may miss." This recipe is not shown on the wire.
- **One key reused.** "To reuse a key, order every writer, retry and invalidator. Invalidate from its lowest version ever through the latest earlier version. Wait for `Acknowledged` on that ticket; after any other ending, send a fresh invalidate. Only then put at an admissible nonzero version above the interval." The runtime's case over the simulated link shows this order on one key with no restart of the owner (`crates/kestrike/src/native/hosted/runtime_tests.rs`): behind an acknowledged invalidate of 5 to 5, a put at 0 and a put at 5 each end `Failed` with status 3, a put at 6 ends `Published`, and a get reads the object put at 6.

"Only the named receipt confirms coverage across restart; a lost reply can hide a commit. A new hold removes the current object at once, leaving a miss gap. Coverage never shrinks. Intervals can widen to include the gaps between them. A saturated page excludes every version of every key on it. If that refusal decides the put, it ends `Failed` with status 3. This order excludes old values, not future misses."

### Versions

Writers and invalidators of a key share its versions, counted from 1. Version 0 stays an accepted input.

- A put at version 0 is refused with status 3 once any interval of the key is held, acknowledged or not.
- A put at a nonzero version is refused with status 3 while an interval holds that version.
- A saturated coverage page refuses every version of the key.
- Status 3 alone is no instruction to retry.

One example, in order, on one key:

| Step | Call | Ends |
| --- | --- | --- |
| 1 | `invalidate(key, 5, 5, ..)` | `Acknowledged` |
| 2 | a put at version 0 | `Failed`, status 3 |
| 3 | a put at version 6 | `Published` |

Step 2 is a fenced zero and no local refusal. The put got a ticket and a completion with the owner's status and endpoint: the held interval excludes version 0. A local refusal is a `Refused` with a cause and no ticket. Nothing in step 2 says to put version 0 again; the service chose a version above the invalidated one for step 3.

## Invalidates

`invalidate(key, low, high, ..)` asks the owner to invalidate the key's versions `low..=high`. The engine sends each INVALIDATE once, and neither the driver nor the handle sends one again. Two invalidates of one key and interval leave one behind the other, each in the turn that ends the one before it.

### What bounds the entries under purges

"Each accepted purge costs one configured entry, repeats included; the deadline bounds its wait and not the retention of an untaken result; there is no reserve, so a full table means `Busy` for new work; a service bounds its concurrent purges and attempts and takes its results; an expiry does not confirm application."

- The entry is one of `entries`, which sizes the handle's table and the request driver's alike. An equal purge that waits unsent behind a pending one of its key and interval holds an entry of its own for all of that wait.
- A purge's entry is free again once its completion was taken and dropped, or the purge was cancelled, and the driver's request behind it retired. A result nobody takes keeps its entry past the deadline, until the table is destroyed.

### What an invalidate removes and fences

- A newly held invalidate removes the key's current object whatever its version and ends the key's fill in flight; `low..=high` is the interval it fences from then on. One whose key and interval match an invalidate still held removes nothing anew; an error removes nothing; a read already holding the object finishes with it.
- Rely on the fence for the interval, not on removal outside it. Ending the fill revokes its right to publish; the owner need not destroy the fill at that instant. The hold fences the interval in this tenure; submitting an invalidate alone does not make the fence durable.
- When the owner's reply for the revocation decides the put, the put ends `Failed` with status 3 (`Contended`). A service may put a version outside the interval again as a new write, with no promise that every such version can refill. Other intervals can still exclude that version. Any held interval for the key excludes version 0. If the key's coverage page saturates, it excludes every version of the key. An invalidate is no receipt for a prior put.

### Receipts

- `Acknowledged` is written only on the INVALIDATED that names the request. The named receipt confirms that the invalidate was applied at the cache. It does not cancel a read of the origin that the service itself has in flight, and it does not fence bytes that the service hands from such a read to its own callers.
- Only `Acknowledged` tells the caller that the owner applied the invalidate. A timeout does not prove that the owner did not apply it. For a sent invalidate that ends `Failed`, `Expired` or by a cancel, no status tells the caller whether it took effect: read each as "may have applied".
- "Only a receipt naming this request acknowledges it; an identical same-session call can expire despite coverage, and a fresh call can evict an uncovered refill."
- An invalidate whose session was replaced ends `Failed`, in the turn in which the driver sees the later session become active. An invalidate whose session ended with no later session active by its deadline ends `Expired` there.
- Which of the three endings a sent invalidate gets rests on one premise: the engine takes no CHALLENGE that echoes a CONFIRM, which rests on an owner that answers a CONFIRM with a READY alone and on a client boot nonce that no earlier client bore. Where the premise fails, one receive batch can hide an activation from the request driver. Its session generation then stays one below the engine's count, and an invalidate sent earlier ends `Failed` one activation late, or `Expired`, or by its cancel. None of the three endings has a meaning the other two lack on whether the invalidate applied.

### Permission to change is not session health

A principal that may read and may not change gets its put ended `Failed` with status 26 (`PermissionDenied`), the owner's status for a denied change. Its invalidate ends `Expired` with no status, since the owner drops it unanswered. A service checks the principal's grant for puts and invalidates at each endpoint, apart from its credentials, its session and its route.

### A purge the owner declines

"READY admits a session, not a purge. A serving owner sends no reply when it declines an admitted purge. Nothing the client reads tells refusal from loss. Only `Acknowledged` on the INVALIDATED matching the session, request, full key and interval confirms application. `Missing` proves nothing. Only the service resends. An equal purge (key and interval) waits unsent behind the pending one. A repeat can evict newer bytes outside the interval."

"Treat any bytes a get returns for the key as possibly the bytes you asked to remove. Where the removal matters, submit a new invalidate with a fresh deadline from your own budget, and bound how many times you resend. Put no newer version of that key that you want kept until that invalidate ends `Acknowledged`. Count only gets submitted after you read `Acknowledged` as free of the removed object. A get already in flight may still return it. Until then validate at origin, bypass or fail the read. Back off and report the unresolved purge at the bound."

- "READY promises no time to purge. The duties and storage cases do not show a warm purge on the wire."
- "Six kinds share `Declined`. Owner counts are for operators; they identify no request to the client and see no link or inbox loss." No split of that count by cause stands at this head.

### A service that only invalidates

Suppose the owner restarts in place, the route still admits the old session's tenure, and the client has admitted no get or put since the restart.

> An expired purge may have applied; expiry proves neither that it did nor that it did not. While the old session is still up locally and the route is unchanged, another invalidate alone need not reconnect.

The new owner drops an INVALIDATE of the old session without applying it. The contract promises no recovery to a service that only purges. An invalidate shows the session policy no silence, whatever its ending, and an idle client sends no probe, so here a further invalidate alone opens no session again; the `Handle` has no call that does, and a process starts one runtime. A get of the purge's own key does where the engine's own wait ends it in silence, with its first frame taken and no datagram of the owner accepted since its admission, by the session policy ([Silence does not name a successor](#silence-does-not-name-a-successor)).

A service that only invalidates still gives its entries room, since both byte limits at zero are refused at load. "Set one limit to one byte; each entry then owns a buffer of one byte, which the start's one debit charges, so a budget sized to the debit exactly grows by `entries` bytes." The byte is one for each entry, not one for each invalidate on the wire, and it is charged once: it is no exemption from the budget.

## A service's own reads of the origin

The client elects no reader of the origin. A loan is no claim on a key, a miss elects no reader, and the receipt of an invalidate does not reach a read of the origin that the service itself has in flight. What a service may rely on is the fence, and a grouping rule of its own.

**The fence.** The owner holds a put's version against the invalidates' coverage, at the put's begin and again at its publication. That is the fence a hosted service has. It is not the engine's rule that an origin read starts behind the grant, which a loan cannot give. So a service names the version of a read from its ordered view of the source before it reads, takes bytes and version from one snapshot, and lets its versions follow its source's order across every writer and invalidator of the key. Version 0 is refused while an interval of the key is held, and a get returns no token of the source's view.

**The grouping rule.** A service may read independently. Where it shares work:

- It groups origin reads by the key and an ordered view of the source, never by the key alone or by a ticket's generation.
- The new group starts with the source's change, no later than the submit of the invalidate that reports it and never as late as its receipt. A caller admitted behind the change joins no group that started before it.
- A late old result finishes its own group and neither satisfies nor overwrites the new one. No old read or its bytes is relabelled as current.
- A put of the old read that ends `Failed` with status 3 is the fence at work and no instruction to try again.
- A service that cannot observe its source's changes gets no read-after-update from this rule.

Nothing in the client orders two runtimes: grouping across processes is the service's, or it accepts the duplicate reads.

What may happen, and no predicted history: two gets of one key ahead of any fill may each get a ticket and each end `Missing`; a get that finds a ready fill or a still-mapped publication of the key joins it; a full local table refuses as `Busy`.

## Sessions and recovery

### Which session policy this runtime has

The request driver opens a session at its first turn: that turn queues the opening and asks for the next turn at once, whose poll offers the HELLO to the transport, and `start` waits for no answer. It opens one again only by its session policy (`crates/kestrike/src/net/driver/policy.rs`), inside the bounds of this `Config`'s two values, `backoff_ceiling_us` and `silence_floor_us`. Neither a caller of the driver nor the `Handle` has a call that opens a session. An opening that spends its resends ends failed, and with no session active a request then ends `OwnerUnavailable`. A late CHALLENGE still reopens that handshake. A count of polls does not time the opening: its resends follow the client's retry time on the runtime's clock, whatever number of turns passes between them.

The READY that replaces a session ends what the session before it held unsettled: its gets end `Failed` with status 20, its puts end `Unknown`, or `NotStarted` where no frame of one was offered, and its sent invalidates end `Failed`. The driver counts the activations it saw (`Driver::session_generation`), under the premise stated under [Receipts](#receipts).

### A session that is replaced

"Its activating READY replaces the session, not settled results. An unsettled get ends `Failed` (6), local status 20, no endpoint or bytes. A spent get ladder can give `Failed`, local 19 and no endpoint. Neither is outcome 9. An unsettled put offered to a send call ends `Unknown` (8), proving neither publication nor its absence. An admitted put not yet offered ends `NotStarted` (5). On observed activation a sent, pending invalidate ends `Failed` without status or endpoint. It may have applied. Deadline, cancel and a matching INVALIDATED accepted before READY in that poll come first. Without activation it can expire. The driver offers an eligible unsent invalidate under the new session."

An opening under way refuses no work of the session that is still active: a get, a put and an invalidate are admitted while that session's route admits them. "Same-owner replacement is not shown on the wire."

### Silence does not name a successor

"A serving successor that lacks the old session, a loading owner, a held start and no owner all stay silent on it. A held start may have exited. Only a new READY shows the successor: another boot nonce at no lower tenure on restart. The client cannot distinguish the other three. Set your deadline. The runtime promises no time to service."

The `Handle` shows a service the READY's boot nonce, shard and tenure in the endpoint's row ([The peer rows](#the-peer-rows)), as the last finished turn left it, and its counters carry no session generation. "With the old session up locally, its route unchanged and no put ending `Unknown`, if cancel decides every get before its wait, even after its first frame was taken, the client need not reconnect."

The session policy opens again with backoff after an opening ends failed, and on silence, on a lost session and on a route that stopped admitting the tenure. Its two values are fields of this `Config`, `backoff_ceiling_us` and `silence_floor_us`, and `start` refuses either outside the policy's own bound, ahead of any native step ([Fields](#fields)). Every opening the policy starts uses the base flow in both directions. Under its per-peer silence rule, a dead flow does not register as silence while another flow from that peer delivers datagrams. The policy's module states the rule, its limits and the conditions under which the client serves again.

A floor below the client's fetch ladder is taken. With it, one request's silence can open a session again sooner than a get in flight would itself have given up, so a put admitted into a short pause of the owner can cost the gets beside it. A service that wants its gets to ride out such a pause sets the floor at or above its fetch ladder. The floor counts from the admission of the oldest request that ended in silence, and from no other get's admission or progress. So a floor at the ladder's length covers the ladder of each get admitted no later than that request, and a get admitted later can still lose its session ahead of its own ladder's end. A service that wants the session opened again sooner shortens the ladder with the floor.

The contract's words for that policy:

- "Let a same-slot get whose first frame the transport took end by its own wait at its deadline. That get or an `Unknown` put can trigger an opening after the floor from admission if no peer datagram arrived since admission. Await a new READY before deciding on a fresh purge." No recovery over another flow is promised. The endpoint's row shows a service a new READY, as the last finished turn left it: `session.activations` counts each activating READY the client accepted, and `session.active` holds that READY's boot nonce, shard and tenure ([The peer rows](#the-peer-rows)). A service that kept the row from ahead of its wait reads a new READY where the count is higher. A request that succeeds is no such evidence: the session that stood before can still serve it. A service that reads no new READY treats its purge as unresolved and bounds it as [A purge the owner declines](#a-purge-the-owner-declines) states.
- "Opening or backoff does not itself refuse work. During either, the old session can serve gets, puts and invalidates if its route admits them. Success does not cancel the retry."
- "From the last missed HELLO of an exhausted train to the next usable HELLO, allow the bootstrap retry interval `r` plus `min(T_open × 2^k, backoff_ceiling_us)`. `T_open = (bootstrap_attempts + 1) × r`; `k` counts prior failures since activation, starting at zero. Add lateness at failure and retry and one turn to send. The handshake follows. A parked CHALLENGE echoing the last HELLO can shorten the gap after engine exhaustion; abandonment voids the echo. This is no recovery bound." No deployed value stands behind these symbols.

### Recovery in place depends on the base flow

On the native transport, the base flow in each direction runs from the sender's base port (source offset 0) to the peer's base port.

- Every opening uses that flow in both directions: HELLO and CONFIRM from the client, CHALLENGE and READY from the owner. An ordinary INVALIDATE and its INVALIDATED receipt use the same base flow in their respective directions. "Ordinary" means request numbers 1 through 2^48 − 1, inclusive.
- Loss of the base flow in either direction prevents a new session for as long as the loss lasts, whether at the initial start or on an owner restart in place. An existing active session can still serve while its route admits it.
- For an ordinary invalidate, INVALIDATED and a replacing READY travel on one flow, which preserves the owner's send order when both are delivered. That order is the ground of an acknowledgment's precision: a receipt from a replaced session cannot acknowledge the invalidate.
- After its predecessor retires, a fresh serial GET takes the lowest free wire slot for the peer at admission. That can be the slot its predecessor just released. A GET sent in a datagram of its own uses the outbound flow of that slot's flow pair. The first 64 DATA fragments of the reply, by fragment index, use the return flow for the GET's own wire slot. A packed GET leaves on the flow of its datagram's first frame. Each later stripe of the reply leaves one flow further, wrapping within the owner's source-port range.
- If the preceding GET has not retired, a fresh GET to that peer can be admitted only on another free slot. The owner can refuse a fresh GET whose wire slot it still binds.
- The evidence for the lab pair includes neither a run nor a provider statement showing that one of its flows can fail while the others carry traffic. The contract promises neither recovery over another flow nor a retry on another slot or flow.

### A recovery of the client's own port

The client's own port recovers in place on the polling thread, behind the publication of the turn whose poll asked for the port's service, and no further turn runs until the recovery returns. The port's service, which reads a reset, and the recovery are what a turn puts off: its poll still makes the port's transmit cleanup, so a buffer the device finished with returns between the poll's sends and the turn's offers, as before. A caller's deadline does not move for it, so a waiting get can spend the rest of its wait without another receive. An answer the client took in that turn reaches its waiter ahead of the recovery's pause, since the turn publishes what it decided before the recovery begins: a put whose result, or a get whose hit, the turn published ahead of its deadline reads its own outcome through `wait`, also where that deadline falls inside the pause. The driver decides nothing more until the recovery returns, and no caller's deadline waits for it: a request that the turn did not decide is ended at its deadline by its caller's `take` or `wait`, inside the pause too, `NotStarted` for a put that still waits in its entry and `Expired` otherwise, or is decided by a turn behind the pause. An invalidate that the same turn's offers send meets the port ahead of that recovery: one the port refuses there is offered again by the next turn, behind the pause, where it is still pending ahead of its deadline, and one the port takes there can be lost with the recovery, and then ends as a sent invalidate whose frame was lost does, `Expired` at its deadline, `Failed` where a later session becomes active first, by a cancel, or `Stopped` where the runtime stops first. A get the engine admits in the turn behind which the port recovers carries that turn's time, which was read ahead of the recovery, so its first retry can be due ahead of its first send, and the frame that then leaves is counted as a resend. `dataplane.recovery` sets the watchdog's deadline for asking for containment, not the time by which the thread polls again.

## Counters

`Handle::counters()` returns an owned snapshot. The table's part is read at the call; the engine's part is as the last finished turn of the polling thread left it; the port's part, six counts and the instant of their read, is as the last read of the client's port gave it ([the client port's counts](#the-client-ports-counts)); the four behind it follow two writes: the request driver's failed polls with its last failure are as the last finished turn left them, and the port's two counts of recoveries are as the last look at the port counted them, behind that turn's publication ([failed polls and recoveries](#failed-polls-and-recoveries)). The counters stay readable behind a stop.

| Field | What it counts |
| --- | --- |
| `fetch: Option<FetchReport>` | The engine's fetch counters over the client's life; absent until a turn has finished |
| `refusals: Option<AdmissionRefusals>` | The gets the engine refused at admission, by cause: `no_session`, `receive_pressure`, `request_pressure`, `unrouted`, each get once for a cause; absent until a turn has finished |
| `entries_in_use: u64` | Entries that are not free at this call: lent, or holding a request, its unread completion, a taken completion not yet dropped, or what a request left to return. Behind a stop it can stay above zero for the life of the handle, so it is no condition of a drain ([`start`, `stop` and the drop](#start-stop-and-the-drop)) |
| `busy: u64` | Calls refused `Busy` |
| `late_results: u64` | Results that came too late for their ticket, where a reply of the owner decided it: a result the polling thread published behind a caller's expiry, a cancel or the stop, and the driver's own count as of the last finished turn. A cancelled put's conclusive answer counts when it arrives, which is no fault; an `Unknown` put and a get the engine failed with no deciding endpoint do not |
| `strangers: u64` | Datagrams the request driver dropped at its receive as of no configured endpoint: the transport attributed them to no peer, or to a peer index the runtime holds no client for. None of them reached a client. As the last finished turn left it, and zero until a turn has finished. Over the native port the count stays zero: the port refuses a frame of a source that is no configured peer at its own frame check and counts it in its own report, of which the snapshot holds the two counts of recoveries alone, so a zero is no sign that no such frame came |
| `bw_in_allowance_exceeded: Option<u64>` | The client port's count of inbound packets the host's bandwidth allowance queued or dropped |
| `bw_out_allowance_exceeded: Option<u64>` | The client port's count of outbound packets the host's bandwidth allowance queued or dropped |
| `pps_allowance_exceeded: Option<u64>` | The client port's count of packets the host's allowance of packets a second queued or dropped |
| `conntrack_allowance_exceeded: Option<u64>` | The client port's count of packets dropped because the host's allowance of tracked connections was spent |
| `linklocal_allowance_exceeded: Option<u64>` | The client port's count of packets dropped because the rate of traffic to link-local services passed the most allowed for the network interface: this allowance is the interface's, not the host's |
| `rx_missed: Option<u64>` | The frames the client's port missed for want of a receive buffer, where the port reads such a count. The native port reads none, so on it this member is always absent ([the client port's counts](#the-client-ports-counts)) |
| `port_read_us: Option<u64>` | The instant of the port read that the six counts above are of, in microseconds on the runtime's clock |
| `failed_polls: Option<u64>` | The client's polls in which the transport failed a receive or a send, or a frame failed to encode or tag, at least once; written with the driver's counters in each turn's report, ahead of that turn's publication; absent until the first turn's report |
| `last_failure: Option<Option<i32>>` | What the last failed poll recorded: absent while no poll has failed, `Some(None)` for a failure with no error number, else the transport's error number; written with `failed_polls` |
| `port_resets: Option<u64>` | The recoveries of the client's port begun, as the last look at the port counted them; absent until the first look's write, which stands behind the first turn's publication and the port's service, and for the runtime's life on a transport with no port |
| `port_recoveries: Option<u64>` | The recoveries of the client's port that left its link up, written with `port_resets`; absent where `port_resets` is |

- "The snapshot sums the engine's reports over all clients." This runtime runs one client, so the fetch counters are that client's report. For the four fields of `refusals` the contract's later words stand in the place of that sum: "A get is one call the handle accepts, with one ticket." Each field "counts a get once, at its first admission offer that the engine refuses" for its cause: receive-buffer pressure, request-slot or request-identity pressure, no session, or no route. "Later refusals of the same get for the same cause add nothing, at the same endpoint or at another. One get can count in more than one field. A turn that does not offer a get does not refuse it." "Each field of `refusals` gives the number of gets the engine refused at least once for that cause, at most the number of gets callers submitted." "No field tells how many gets waited or how long one waited. None counts distinct customers, `Busy` calls with no ticket, lost packets or a peer's refusals." The request driver keeps the four counts, and no member of the snapshot carries the engine's own counts of refused offers, repeat offers of one waiting get among them. A revision before the driver counted by operation gave those counts of offers in the four fields: "Do not combine the old and new values in one series labeled “refused offers”."
- The figure counts answers that came too late for their ticket, the table's and the driver's, and no ending that no reply decided: a dropped result that reads `Expired`, `Cancelled`, `NotStarted` or `OwnerUnavailable` is never counted, since it carries no result of the owner. A cancelled put's answer counts when it arrives, which is no fault. The count says of no request whether it took effect.
- A cancelled put's `Published` or `Failed` answer that arrives later counts as a late result; its `Unknown` does not. There is no final take behind a discard: a service that needs the answer keeps the ticket. The sum of the table's count and the driver's saturates at the largest value.
- The snapshot holds no key epoch and no count of decided rekeys. The peers' rows are read by a call of their own, `Handle::peers` ([The peer rows](#the-peer-rows)). Of the native transport it holds the client port's six counts and, of the transport's own report, its two counts of recoveries and no other count.
- A rising `failed_polls` tells a receive or a send that the transport failed from an owner that stays silent, and a rising `port_resets` tells a recovery of the port from both. A frame lost on the wire, a frame the device dropped or never sent, a frame the port or the client discarded on receipt, and a send the port took short or took none of with no error each leave all four flat by themselves. Two of them can also begin a recovery behind their turn's publication, which raises `port_resets`: a post that may have left a frame with the device, and a loss whose fault makes the device announce a reset or raises a reset-cause counter the port checks. A recovery shows in the port's two only in a look's write behind its return.

### The peer rows

`Handle::peers(rows)` copies one row for each configured endpoint, in configuration order, into the caller's slice and returns the count of rows. This runtime serves one endpoint, so the count is 1 once a turn has finished. A slice that holds fewer rows than the count is written none: the call returns the count, and the caller calls again with a slice that holds it. The rows are as the last finished turn of the polling thread left them: a turn that could have changed a row writes them with its counters, ahead of the terminals its driver decided, and every other turn keeps them. Until a turn has finished the call returns 0 and writes nothing. The call waits for the lock of the turn's report alone, which is held for the copy. It allocates nothing and leaves no note for the polling thread, so it causes no read of the port. The rows stay readable behind a stop, as the last turn left them.

| Field | What it holds |
| --- | --- |
| `slot: u32` | The slot the configuration lists the endpoint under, by its index in `slots` |
| `admitted: bool` | Whether the endpoint's last activating READY named its slot's declared shard: the request driver offers the slot's requests to such an endpoint. It says nothing of whether that session still stands, which `session.active` shows |
| `fault: Option<Shard>` | The slot's fault at this endpoint: the shard its last activating READY named in place of the declared one. The endpoint is offered no request while it stands, which is until its next activating READY |
| `session.state` | Where the engine client's latest opening stands: `Idle`, `Opening`, `Active` or `Failed`. It does not say whether a session serves, which `session.active` alone shows: `Opening` and `Failed` can stand beside an active session that still serves, and `Active` beside none once that session's send sequence was spent |
| `session.activations: u64` | The activating READYs the client accepted over its life |
| `session.active: Option<ActiveSession>` | The active session as the READY that activated it declared it: the owner's boot nonce, which differs between two boots of one owner, the shard and the tenure. Absent while no session is active, which means that the driver observed none, never that the owner sent no READY |

Give every client of a service the same slot order, count, key function and declared numbers: the order, the count and the key function are checked by nothing on the wire.

### The client port's counts

The seven members behind `strangers` are the client port's: five allowance counts, the port's count of missed frames, and the instant of the read they are of. The contract's words on them stand here in quotation marks, and a sentence outside them is this guide's. On the native port `rx_missed` is always absent: the port makes no call of the device's basic statistics and reads no other count in that one's place. That is no sign of zero missed frames. The count is withheld because the safety of its read is not established.

**Each count by itself.** "An unsupported or failed count is `None`; it neither hides its neighbors nor keeps its older number. Only a measured zero is `Some(0)`. An allowance name not found on this port stays missing for the runtime's life." The port looks an allowance name up at a read until one lookup concludes, and reads by the ID it found from then on: "once" is one conclusive lookup in an initialization of the port's driver. A lookup concludes with the ID, or with the library's answer that the port lists no such name, and that name then stays missing. A lookup that fails for any other cause concludes nothing: the count reads missing at that read and the name is looked up again at the next. A re-initialization of the driver, which a recovery of the port runs, lets the IDs go; in the snapshot a recovery ends the port's counts all the same. `EnaPort::allowances`, the read of all five or none, fetches by ID only where all five IDs were found; a name whose lookup has not concluded is looked up again at that read, which is no fetch.

**When the port is read.** "A call returns the owned snapshot without waiting for a port read. It leaves a note but wakes no thread. The next finished turn takes the note. On a valid port the hosted shell reads if there has been no read yet or at least one interval has passed since the last read began. Otherwise it drops the note; no timer keeps it for later. All callers share the limit of at most one read per interval. Its working value is 1 second; adoption of an operating value requires a later comment." The interval is `PORT_READ_INTERVAL_US`, a constant of the shell; no field of `Config` sets it. "The next finished turn" is, in the shell, the next turn of the polling thread to reach its pickup of the note while the runtime runs on a port: a turn takes the note behind its starts and ahead of the driver's turn. A note left behind a turn's pickup, during the driver's turn among them, is not taken by the turn that finishes next. It waits for the pickup of the turn behind that one. A close of admission that a turn sees at its drain prevents that turn's pickup, and a close that comes behind the drain does not: that turn still takes a note. A stop begins with that close, so a note can stand untaken from the start of a stop, and behind a stop that has ended no turn takes one. The turn that takes a note reads the clock there, once: that reading decides whether an interval lies between the last read's instant and it, and it dates the read the turn asks. The C interface's call of the counters copies the snapshot and leaves no note.

**The instant.** `port_read_us` is "taken in microseconds on the runtime's one monotonic clock as the read's first device call begins. It dates that read even if a count is missing. A service sees the six and their instant together, unchanged across calls and finished turns between reads unless invalidated as described below. After stop it sees the seven as last written." One write under the lock of a turn's report carries all seven, so no snapshot holds counts of two reads. The instant is the clock's reading where the turn took the note that asked the read. It stands ahead of the read's first device call and not at it: the turn's work on the driver, its publication and the port's service lie between the two. So an instant a caller reads ahead of its call is at or before the instant of the read that call's note asks, and the instants of two reads stand an interval or more apart.

**What a note does not promise.** "On an idle runtime the turn that takes the note comes within `idle_sleep_us`. If that idle period is at least the interval, the turn can read the port an interval or more after the caller's last call. There is no maximum age for the counts and no deadline for a fresh read. A service needing counts read at or past a bound can take the bound from `Handle::now_us()` and call again until a present `port_read_us` reaches it, limiting the wait by its own clock." `idle_sleep_us` bounds the sleep an idle polling thread asks for, and not the time to the pickup: a turn's own work, a recovery of the port and the system's scheduling add to it.

**What a call costs.** "A service that never calls the counters causes no such read. A call can cost the polling thread a port read on the next turn; steady calls can put one such read per interval inside what the service times. Reading the five allowance counts costs commands on the device's admin queue on that thread." The read a call asks for runs on the polling thread, in the turn that takes the call's note. It can overlap the call that left the note: the polling thread can take the note and write the read while the call still copies its snapshot, so that call can itself return the read's numbers, and the read can as well fall inside what the caller times next. On the native port a read costs one metrics command on the device's admin queue where an allowance ID was found, and none where every name is kept as not listed, in which case the look still writes its instant. A name whose lookup has not concluded costs a lookup at that read, which is no fetch.

**When all seven are missing.** "Until the first port read, all seven are `None`. From the end of the first turn whose report shows a recovery of the port started, all seven are `None` for the rest of this runtime's life, even if recovery leaves `link` `up`. A turn that reports `down` or `lost` has the same lasting effect. This overrides a read in that turn, with or without a note and regardless of the interval. The shell makes no counters read while `link` is not `up` and none after invalidation. There is no delta across the break." `link` there is the native transport's link, `Link::Up`, `Down` or `Lost` of `crates/kestrike/src/native/burst.rs`; the snapshot has no member of that name. Over the simulated link and over the transport that no datagram crosses "there is no port read and all seven are always `None`."

**Where the read stands.** The polling thread lends the driver its transport through a wrapper, and the read is that wrapper's second word. The thread's loop makes the wrapper's look at the port once a turn, directly behind the port's service, which runs behind the turn's publication ([A recovery of the client's own port](#a-recovery-of-the-clients-own-port)). Where the turn took a note that asks a read, the look reads the port there, on the polling thread, with neither the table's lock nor the report's held and with no answer of that turn waiting behind the read, and the seven are then written in one write under the report's lock. So a snapshot taken behind that look's write holds that turn's read, and one taken behind the write of the look that found the port recovered holds all seven absent. A turn publishes its answers ahead of its look, so a caller that holds a completion of a turn can take a snapshot ahead of that turn's write of the seven. The transport's trait `Datagrams`, the request driver and its counters take no part in it. No C form of the seven exists: the record of the C interface has no member for them ([The counters](c-interface.md#the-counters)).

**What the driver's source shows.** The lines are of the DPDK commit that `crates/spdk-sys/native/install.sh` pins as `DPDK_COMMIT`, in `drivers/net/ena/ena_ethdev.c` unless another file is named; the install's patches of that file add lines above them, six above each line cited below line 3352 and eight to thirteen above each line cited from there on.

- The cost of a port read. The read of the five allowances is one call of `rte_eth_xstats_get_by_id`, whose driver function fetches the device's metrics once in a call, by one admin-queue command (lines 3630 to 3640). The native port makes no call of the device's basic statistics, so a port read costs one metrics command on the device's admin queue where an allowance ID was found, and no command where none was: with all five names kept as not listed the read fetches nothing, and the look still writes its instant beside six absent counts. A name not yet resolved costs a lookup at that read, which is no fetch. The polling thread makes at most one port read in an interval. The port attaches with no control-path poll interval, so the admin queue completes by interrupt (lines 2451 to 2455): the polling thread waits on each command's completion event until the interrupt thread's handler marks it or the admin queue's completion timeout passes (`drivers/net/ena/base/ena_com.c`, lines 780 to 787). A command the device leaves unanswered holds the polling thread for that timeout, three seconds unless the device's capabilities name another (the same file, lines 12 and 2600 to 2607). How long one read holds the polling thread on the client's port is not measured here.
- What a reset does to the counts. The five allowance counts are the device's and are fetched at each read that holds an ID to fetch by; the driver's source does not say what a reset of the function does to them. Behind a recovery the snapshot does not depend on it, since a recovery ends the port's counts.
- The sixth member. The native port reads no count of missed frames: it makes no call of the device's basic statistics, so `rx_missed` is absent on it at every read. That is no sign of zero missed frames. The count is withheld because the safety of its read is not established.
- A failed fetch of the five allowances reads absent, where the linked native install was built from the patches of `crates/spdk-sys/native/patches/`. At the pinned commit `ena_copy_customer_metrics` returns nothing and leaves its buffer unwritten where its command fails (lines 3311 to 3352), and `ena_xstats_get_by_id` copies each metric from that buffer, a local it does not initialize (line 3616), and counts the ID as read all the same (lines 3635 to 3644). The install's patch `crates/spdk-sys/native/patches/0004-ena-report-failed-metrics-copy.patch` has the copy return its command's result and has the read by ID neither write nor count a metric behind a failed copy, so that read returns a count below the number of IDs asked for. The port takes the values of a read by ID only at the full count (`counted` in `crates/kestrike/src/native/ena.rs`). So a fetch of the five that fails at the device gives each of the five absent, together: the contract's sentence "An unsupported or failed count is `None`" holds for each of the five, and `rx_missed` is absent on this port at every read. `EnaPort::allowances`, the read of all five or none that a port's startup report makes, reads through the same call and returns none there. A command that times out also stops the driver's admin queue (`drivers/net/ena/base/ena_com.c`, lines 817 to 820), which then refuses the next command (the same file, lines 315 to 317), and the driver's watchdog asks for a reset of the device (`drivers/net/ena/ena_ethdev.c`, lines 1992 to 1997), whose recovery ends the port's counts.

### Failed polls and recoveries

The four members behind `port_read_us` are `failed_polls`, `last_failure`, `port_resets` and `port_recoveries`. The first two are the request driver's own; the last two are counts of the native transport's report. "Each counts over the runtime's life: no recovery, session, lost link or stop sets one back. Each is as the last finished turn left it, as `fetch` and `refusals` are. Until a turn has finished, all four are `None`." The contract's words on them stand here in quotation marks. Of the port's two, "as the last finished turn left it" reads as the last look at the port left it: that look stands behind its turn's publication, and the paragraph below on where the four are written states the window between the two writes. Until the first look's write the port's two read absent, also over a port; a transport with no port reads them absent for good.

**What counts as a failed poll.** "`failed_polls` counts the client's polls in which the transport failed a receive or a send, or a frame failed to encode or tag, at least once. It counts polls, not failures: a poll that fails twice counts once. The failed poll's other receives and sends stand, and its turn does everything else a turn does. A send the transport took short, or took none of with no error, is no failure. Nor is an invalidate the transport fails at its offer: the engine reads it as no room and offers it again." In this client the engine answers such an offer as no room, and it is the request driver that keeps the invalidate and offers it again while it is still pending.

**What the last failure holds.** "`last_failure` holds what the last failed poll recorded, its last failure where it failed more than once. It is `None` while no poll has failed. It is `Some(None)` for a closed transport, for a failure with no error number and for a frame that failed to encode or tag, alike. Otherwise it is `Some(Some(n))`, where `n` is the transport's error number. On the client's port the transport's own numbers are the platform's `EIO`, `ESTALE` and `EINVAL`. A send whose every packet the device refused to prepare carries the number the device driver left, which can be 0 where the driver set none; `Some(Some(0))` is a failure all the same. No list of numbers is promised. The value stays behind later polls that the transport served. A rise of `failed_polls` between two snapshots is what shows a new failure."

**The number of a refused prepare.** `EnaPort::tx_prepare` clears the thread's error number ahead of the device's prepare and reads it where the prepare took fewer packets than it was offered (`crates/kestrike/src/native/ena.rs`, lines 905 to 909), and the burst fails a send of which the prepare took none with that number (`crates/kestrike/src/native/burst.rs`, lines 909 to 913). So the number reads 0 where the driver set none, by the clear ahead of the call. Where the driver set one it is a platform error number, positive, and not its negation: at the DPDK commit that `crates/spdk-sys/native/install.sh` pins as `DPDK_COMMIT`, `eth_ena_prep_pkts` (`drivers/net/ena/ena_ethdev.c`, lines 2894 to 3047, each six lines lower behind the install's patches) writes `rte_errno` as `ENOTSUP` or `EINVAL` ahead of each return that stops short of the packets offered (lines 2925, 2936, 2980, 2986, 2999, 3020 and 3031), and as the negation of the checksum preparation's result (lines 3038 to 3041), which is 0 or `-ENOTSUP` (`rte_net.h` of the install, lines 109 to 220). Three further writes stand under `RTE_LIBRTE_ETHDEV_DEBUG` (lines 2951, 2963 and 2968), each a positive number as well: the third is the negation of the result of `rte_validate_tx_offload`, which is 0 or `-EINVAL` (`rte_mbuf.h` of the install, lines 1910 to 1939). `rte_eth_tx_prepare` hands the count of `eth_ena_prep_pkts` on (`rte_ethdev.h` of the install, lines 6789 to 6792) and states the numbers as `EINVAL` and `ENOTSUP` (lines 6745 to 6747). The driver's function passes a packet that asks no offload ahead of every check (lines 2914 to 2916), and it has no return that stops short and leaves the number unwritten.

**What counts as a reset and a recovery.** "`port_resets` counts the recoveries of the client's port begun. A recovery begins where the device announces a reset, where a checked reset-cause counter rises or cannot be read, and where a post may have left a frame with the device. A recovery whose watchdog could not arm counts, though it touched no device. `port_recoveries` counts the recoveries that left the link up: every stage succeeded and the watchdog was disarmed before it expired. A recovery that fails raises `port_resets` and not `port_recoveries`." "No recovery begins while the link is not up. So `port_recoveries` equals `port_resets` or is one less. One less means that the last recovery left the link down or lost; the four do not tell which."

**Where the four are written.** The four reach the snapshot in two steps, each under the lock of the turn's report: the first is a turn's report, the second the write of the look at the port. The driver's two stand in the driver's counters, which a turn's report records ahead of the turn's publication, as it records `fetch` and `refusals`. The port's two come from one copy of the transport's report, which the polling thread's look at the port takes behind the port's service ([A recovery of the client's own port](#a-recovery-of-the-clients-own-port)) and, with the link's state, judges the port's seven members by: "That read copies the report and makes no device call." The look writes the two under the lock of the turn's report, in the one write that ends the seven where it ends them. The two need no note and no read of the port: the first look writes both whether or not its turn asked a read, `Some(0)` where no recovery has begun, and where that turn did ask a read and the port stands valid, the same look reads the port and writes the seven with them. A look that writes no seven and finds the two as it last wrote them writes nothing. A recovery runs behind its turn's publication and the look stands behind its return, so no snapshot counts a recovery in progress. Between a turn's report and the look behind that turn a snapshot holds `failed_polls` and `last_failure` of that turn beside the port's two and the seven as the look before left them; behind the first turn's report the port's two and all seven are absent still, on a port as on a transport with none. "`failed_polls` and `last_failure` change only in the first step, and `port_resets` and `port_recoveries` only in the second. After stop a service sees them as last written."

**The four when the seven are missing.** "No recovery, no link that is down or lost and no missing port read makes one of the four missing. In the snapshot whose turn first makes all seven missing for the runtime's life, `port_resets` is above zero. Where the seven are missing and `port_resets` reads `Some(0)`, no recovery has begun and no port read has stood yet. Where the seven are missing, `port_resets` is above zero and `port_recoveries` equals it, every recovery left the link up, and the seven stay missing all the same. Where it is one less, the link stays down or lost. From the next finished turn on, each poll then fails at its receive: `failed_polls` rises at every finished turn and `last_failure` reads `Some(None)`." Each of these readings is as of the last look at the port: a recovery that runs while a snapshot is taken shows in it only behind its return.

**What a service can and cannot tell.** "A rising `failed_polls` tells a receive or a send that the transport failed from an owner that stays silent: under a silent owner on a serving port it stays flat. A rising `port_resets` tells a recovery of the port from both." "While a recovery holds the polling thread, the four stay as they stood when it began: the driver's two already reflect that turn, and the recovery can show in the port's two only in a look's write after it returns." "A failed poll also counts a frame the client failed to encode or tag, which is no fault of the port. The four do not tell a frame lost after the port took it, or before the port handed it in, from a silent owner. Such losses are frames lost on the wire, frames the device dropped or never sent, frames the port or the client discarded on receipt, and sends the port took short or took none of with no error." Each of them leaves all four flat by itself. Two of them can also begin a recovery behind their turn's publication, and the look behind it records the rise of `port_resets`. One is a post that may have left a frame with the device: that send too is short with no error, and a frame that the same poll offers behind such a post is failed with `EIO`, so that poll can count as a failed one. The other is a loss whose fault makes the device announce a reset, or raises a reset-cause counter the port checks, as a receive fault of the device raises one of the four receive counters of `RESET_CAUSES` (`crates/kestrike/src/native/ena.rs`): the receive that lost the frame returns no error, so `failed_polls` stays flat unless the recovery leaves the link down or lost. "Some of them show in the seven while the seven stand."

**On other transports.** "`failed_polls` and `last_failure` are the driver's, and they stand on every transport. On the transport that no datagram crosses, receive and send never fail: `failed_polls` rises only for a frame that failed to encode or tag. On the simulated link and on the transport that no datagram crosses there is no port report: `port_resets` and `port_recoveries` are `None` for the runtime's life."

**Where the read belongs.** The copy is the same word of the polling thread's wrapper that reads the port's counts, on the hosted shell's own bound on the lent transport. The transport's trait `Datagrams`, the request driver and its counters gain no member or bound for it. No C form of the four exists: the record of the C interface has no member for them ([The counters](c-interface.md#the-counters)).

### What the native transport's report counts

The native transport keeps a report of its own, `BurstReport` (`crates/kestrike/src/native/burst.rs`). Of it this snapshot carries two counts and no other: `resets` as `port_resets` and `recoveries` as `port_recoveries` ([failed polls and recoveries](#failed-polls-and-recoveries)). Of the counts it does not carry:

- `sources` counts datagrams built to send, by this host's source-port offset, before device acceptance.
- `received` is one total of the datagrams the port returns, before validation.
- `dropped` counts drops by reason.
- No count is by the peer's source-port offset, so the report shows neither a quiet peer offset nor delivery on a particular peer offset.

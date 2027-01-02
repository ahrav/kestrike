/* SPDX-License-Identifier: MIT OR Apache-2.0 */
/*
 * Kestrike's C interface: the hosted client of a Kestrike cache, in the
 * shared library `libkestrike_c.so`. A program starts the hosted client once
 * in its process, takes the handle of its runtime, makes its requests
 * through that handle, and stops the runtime before it exits. The header is
 * valid as C11 and as C++17.
 *
 * A program is built against the header of the library it loads. The library
 * reads a record at its own size and version alone: a program built against
 * a header of another revision is rebuilt with the matching one, also where
 * its records would otherwise fit.
 *
 * Every call but kestrike_version returns an int32_t: KESTRIKE_OK,
 * KESTRIKE_REFUSED for an argument the library refused, or KESTRIKE_PANICKED.
 * A call that returns anything but KESTRIKE_OK wrote no out-parameter, but
 * for one: kestrike_start writes its result where it returns
 * KESTRIKE_START_CONTAINED.
 * kestrike_start alone returns more: a start error's number. What else a
 * call answers is a member of its out-record. A value that can be absent
 * stands beside a presence member, KESTRIKE_ABSENT or KESTRIKE_PRESENT, and
 * the number zero never marks absence: the library writes no zero into a
 * presence member, and zero is a member of no enumeration.
 *
 * The runtime belongs to the process that calls kestrike_start. That process
 * creates every other process it needs before the call and is not forked
 * from then until it exits; the library has no call for a fork and no value
 * for a copy. The calls may be made from any thread. No thread is cancelled
 * while it runs a call of the library, and a cancellation recovers no thread
 * from a start or a stop under way. The storage a call writes
 * into stays writable until the call returns, and no other call and no other
 * thread uses it meanwhile: the library's lock guards its tokens, not a
 * caller's memory. The library writes to the process's error stream from a
 * thread of its own (the native libraries' log lines, which it takes from a
 * bounded queue, the native log of the port driver's re-initialization, in
 * a port's recovery, among them; a start replays the log it captured of the
 * environment's initialization only where it returns
 * KESTRIKE_START_STAGE_ENVIRONMENT, through that queue and ahead of that
 * return, so that a host reads there why its environment did not start,
 * and elsewhere replays none of it, which is no promise of silence there:
 * the
 * capture takes the environment's log stream and no other sink, and where
 * it cannot be set up the start returns KESTRIKE_START_STAGE_ENVIRONMENT
 * ahead of the initialization)
 * and from the thread of a call that panics (the panic's report, ahead of
 * the guard's return). On AArch64 the load of the library writes one line
 * there and ends the process with status 126 where the CPU lacks a feature
 * the library's CPU check compares; that write first sets the action of
 * SIGPIPE and of SIGXFSZ to ignore. Under
 * the default action of SIGPIPE a write to an error stream whose reader is
 * gone ends the process, so a host keeps that stream readable or sets the
 * action of SIGPIPE to ignore ahead of kestrike_start; the notice of a start
 * that holds is safe either way. A write to an error stream that is a
 * regular file raises SIGXFSZ where it starts at or past the process's file
 * size limit: the write's position counts, not the file's length alone. The
 * signal's default action ends the process, with the device as it stood. So
 * a host gives the library an error stream that cannot reach that limit, or
 * sets the action of SIGXFSZ to ignore ahead of kestrike_start. The two
 * signals bind every write of the library to the error stream but the line
 * of a refused load, the native libraries' log lines, the report of a panic
 * of the polling thread, and the notices written through the hold: of the
 * writes this comment names, they bind the report of a panic on the calling
 * thread alone. The thread that writes the native libraries' log lines
 * blocks both on itself ahead of its first write, and SIGTTOU with them,
 * and the polling thread blocks the three on itself as the first act of its
 * body, so the native log, and the report of a panic of the polling thread,
 * are written with the three blocked: a write of either thread that one of
 * the two would answer fails as a write, and a line of a process in the
 * background of a terminal that has TOSTOP set goes to that terminal and
 * stops no thread. The thread of a notice written through the hold first
 * blocks both, and
 * SIGTTOU with them, so that a notice of a process in the background of a
 * terminal that has TOSTOP set goes to that terminal and stops no thread:
 * the notice of a start that holds, and the notice of a containment, which
 * the hosted client writes where the port's stop stays unproven, where the
 * teardown passes its deadline, and where a recovery of the port in place
 * passes its own. The first line of a containment's notice speaks of a stop
 * in each of the three, and the notice can come while the runtime serves: it
 * shows no start and no stop under way. Ahead of each of the two notices, and
 * where its attempt is skipped, the parking thread sets the action of SIGINT,
 * SIGHUP and SIGQUIT to ignore for the whole process, over an action the
 * program set. From then on none of the three ends the process and no
 * handler of the program runs for them; SIGTERM keeps the action the program
 * gave it. The polling thread writes
 * none of the native libraries' lines: the queue takes a line without a
 * wait or drops and counts it, and a stop waits for that thread and, for at
 * most two seconds, for the queue's; a start that returns
 * KESTRIKE_START_STAGE_ENVIRONMENT has waited for the queue's thread twice,
 * for at most two seconds each. The queue's thread writes to the file that
 * descriptor 2 named at the start's environment stage, whatever that
 * descriptor names later. A start whose descriptor 2 is closed at that
 * stage is refused with KESTRIKE_START_STAGE_ENVIRONMENT, so a host keeps
 * descriptor 2 open across kestrike_start. A host holds no lock of its error
 * stream across a call of the library, and keeps that stream drained. The
 * guide
 * `docs/agents/c-interface.md` states the rest of what a caller relies on.
 */

#ifndef KESTRIKE_H
#define KESTRIKE_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/*
 * The generation of the interface's ABI: this constant, the second head word
 * that KESTRIKE_CONFIG_INIT writes, and the number kestrike_version returns.
 */
#define KESTRIKE_ABI_VERSION 6

/* What a call returns. */
#define KESTRIKE_OK 0
/* The library refused an argument; nothing was written and nothing changed. */
#define KESTRIKE_REFUSED 1
/*
 * A panic inside the call, which the library caught: the library is built
 * with panics that unwind and compiles under no other strategy. The panic's
 * report is written to the error stream ahead of this return. Where the
 * calling thread panicked, that thread wrote the report, so a host that
 * reads this number for such a panic kept that stream readable or SIGPIPE
 * ignored. Where the polling thread panicked, it wrote its report with
 * SIGXFSZ, SIGPIPE and SIGTTOU blocked on itself, so there the number says
 * nothing of the stream.
 *
 * NOT KEPT for one return, in the sentence above on the log that a start
 * captured of the environment's initialization. It says that a start
 * replays that log only where it returns
 * KESTRIKE_START_STAGE_ENVIRONMENT and elsewhere replays none of it. A
 * start whose native initialization was entered and failed with no
 * environment handed back returns KESTRIKE_START_CONTAINED, at the end
 * that the notice at KESTRIKE_START_STAGE_ENVIRONMENT below names, and
 * makes its attempt at that replay ahead of that return. The replay is
 * an attempt: each line is offered to the bounded queue once, a line
 * that the queue or the host's memory refuses is dropped and counted,
 * and the start then waits a bounded time for the queue. It promises the
 * delivery of no line.
 *
 * From kestrike_start and from kestrike_stop the number leaves the
 * out-parameter as it stood, and such a stop spent its token. From either
 * call it says that the polling thread may have ended with no release run:
 * the process then stays alive until the host or the device is confirmed
 * contained from outside.
 *
 * A containment is no panic and has numbers of its own:
 * KESTRIKE_START_CONTAINED from a start, a report whose `stages_present`
 * reads KESTRIKE_PRESENT from a stop, KESTRIKE_CAUSE_CONTAINED from a get,
 * an invalidate, a lend, a put and a rekey, and KESTRIKE_OUTCOME_CONTAINED
 * in the completion that a take or a wait writes.
 */
#define KESTRIKE_PANICKED 2

/*
 * What kestrike_start returns beside the three above: its start error. Each
 * wrote nothing, but for KESTRIKE_START_CONTAINED.
 *
 * KESTRIKE_START_STARTED: the process's one start is taken. A start is under
 * way, or an earlier one took it: one that came up, running or stopped, or
 * one that failed behind the point that spends it. The number names no
 * runtime and no token, and the call took no native step. The one start is
 * held for one loaded image of this library: a process that also links the
 * client directly is outside what the library promises.
 *
 * KESTRIKE_START_CONTAINED: the hosted client returned the start as
 * contained, as kestrike_start states. It is the one start error whose
 * call writes `result`: the stages the start holds, and no runtime's
 * token. The start is spent, and the process stays alive until the host or
 * the device is confirmed contained from outside.
 *
 * These contained-result and stay-alive obligations remain binding. The
 * end that the decision of 2027-01-02 names, "A hosted start whose
 * native initialization was entered and failed ends contained, whatever
 * its network function reads": the hosted start claimed its function and
 * entered native initialization; its probe ran or may have run, its
 * environment stage returned no environment, no port showed control and
 * no subsequent reset was read back. NOT KEPT here are safe leave on an
 * earlier environment-stage refusal and the promised ordinary refusal
 * when bus mastering reads off and Transactions Pending then reads
 * clear. The changed linked start returns contained instead. Both
 * promises remain owed; no obligation on a contained start is withdrawn.
 * If this end cannot be ruled out, keep the process and its remaining
 * memory alive until the host or the device is confirmed contained from
 * outside. The return is not confirmation. The failed-client history
 * comes from the code and a scripted card, not a run on a device. This
 * build retains the boot mark and the mappings' directory lock at this
 * end, even if the release ran to its end. The notice at
 * KESTRIKE_START_STAGE_ENVIRONMENT below states the end, both promises
 * and what runs showed.
 *
 * KESTRIKE_START_CONFIG_RECORD and the numbers KESTRIKE_START_CONFIG_*: the
 * configuration was refused ahead of any native step, and this call did not
 * spend the process's start. It does not show that the start is free: the
 * record is judged ahead of the one start, so the corrected record starts
 * in the same process where no earlier call took the start, and returns
 * KESTRIKE_START_STARTED where one did. KESTRIKE_START_CONFIG_RECORD is the
 * record itself: its size or its version is not the library's own, so the
 * program was built against another header. Every other number names the
 * member whose check refused first. A check that holds one member to another
 * names one of the two, and the cure can lie in either: a client's `batch`
 * above `reserve` returns KESTRIKE_START_CONFIG_CLIENTS_BATCH where
 * `reserve` is the one that is wrong.
 *
 * The numbers KESTRIKE_START_STAGE_*: a stage of the start refused, behind
 * the release of what the start acquired. What a stage's number that the
 * start returns shows of the client's network function follows the number.
 * KESTRIKE_START_STAGE_THREAD and KESTRIKE_START_STAGE_ARENA: this call did
 * not enter the environment's native initialization, whose probe maps,
 * enables and resets the function, and touched no function.
 * KESTRIKE_START_STAGE_ENVIRONMENT: this call did not enter that
 * initialization, or the function's bus mastering read off with no
 * request of its own pending: by the library's own clear read back where
 * that initialization returned and the start then refused its
 * environment, with the function's reset read back as well where that
 * refusal is a page hold that left the environment live and not ready,
 * and otherwise by reads where the library made no write.
 *
 * This is the warning of the end that the decision of 2027-01-02 names.
 * This warning applies when the hosted start claimed its function,
 * entered native initialization, and its environment stage failed
 * without handing back an environment. The probe ran or may have run; no
 * port of this start shows control and no subsequent reset was read
 * back. A missing probe line, even in a nonempty log, is not proof that
 * the probe did not run. The native call may itself have failed, or it
 * may have succeeded before the timers or core check failed.
 * NOT KEPT for this end: an environment-stage refusal does not establish
 * that the process may safely end. On the quiet pair of readings the
 * guide (docs/agents/hosted-client.md) promises the ordinary refusal. At
 * this end the changed linked Rust start returns StartError::Contained {
 * held }; the C call returns KESTRIKE_START_CONTAINED (4) and writes the
 * completed stages and no usable token. This is a return, but not the
 * promised refusal on those readings. Where the earlier check failed,
 * containment was required already. Both the refusal and safe leave to
 * end remain owed; neither promise is withdrawn. If this end cannot be
 * ruled out, keep the process and its remaining memory alive until the
 * host or the device is confirmed contained from outside. The return is
 * not that confirmation.
 * At this end the ordinary refusal is promised on the quiet pair of
 * readings. When the affected earlier library checked the function, it
 * returned this stage's number only if a valid command-register read
 * showed bus mastering off and Transactions Pending then read clear. It
 * could also return the number without either stop reading: the native
 * call had failed, no page hold had been refused in that call, and the
 * nonempty captured log lacked a probe line for the claimed function. An
 * empty log did not select that path. On the unchecked path the number
 * established neither non-entry into native initialization nor the
 * readings stated above.
 * As the decision of 2026-12-26, amended 2026-12-29, records, an owner's
 * ENA on a host without an IOMMU kept writing the owner's memory after
 * its bus-master clear read back, until its own reset. No device run
 * recorded by this project shows those writes at a hosted client's
 * failed environment stage with no environment returned; that history
 * rests on the code and a scripted card.
 * At this end this library's stop check writes nothing to the function.
 * It attempts one read of the command register and, if that read shows
 * bus mastering off, waits for Transactions Pending to read clear. This
 * build retains the boot mark and the mappings' directory lock at this
 * end, even if the release ran to its end. A completed release on the
 * earlier ordinary-refusal path could give back the lock and attempt to
 * lift the mark. A start that did not enter native initialization keeps
 * its existing return and acquires no new hold.
 *
 * KESTRIKE_START_STAGE_REGISTRATION through
 * KESTRIKE_START_STAGE_DRIVER, by their numbers: the function's bus
 * mastering read off with no request of its own pending, by a proven stop
 * of the port, by the library's own clear read back, or by a read where
 * the library made no write. A start that its registration or its port's
 * attach refused returns its number only behind the function's reset as
 * well, read back through a port of this start's environment, ahead of
 * everything its release gave back: a clear alone returns no such start,
 * and neither does a read of a function that no port holds. The
 * library clears a function's bus mastering only where a port of this
 * start's environment holds the function; where none does, it writes
 * nothing and reads the function's command register once. So behind each
 * returned stage's number the process may end, as the table at the calls
 * states, each row by its own ground. Where a number's ground cannot be
 * shown, kestrike_start returns no stage's number: it returns
 * KESTRIKE_START_CONTAINED, as below.
 *
 * NOT KEPT on the end that the notice at
 * KESTRIKE_START_STAGE_ENVIRONMENT above names: this permission is not
 * established there. This end: the hosted start claimed its function and
 * entered native initialization; its probe ran or may have run, its
 * environment stage returned no environment, no port showed control and
 * no subsequent reset was read back. NOT KEPT here are safe leave on an
 * earlier environment-stage refusal and the promised ordinary refusal
 * when bus mastering reads off and Transactions Pending then reads
 * clear. The changed linked start returns contained instead. Both
 * promises remain owed; no obligation on a contained start is withdrawn.
 * The earlier library can also return the environment-stage number at
 * this end without either stop reading. If this end cannot be ruled out,
 * keep the process and its remaining memory alive until the host or the
 * device is confirmed contained from outside. The return is not that
 * confirmation. The failed-client history comes from the code and a
 * scripted card, not a run on a device. That notice states the end, both
 * promises and what runs showed.
 *
 * No number says that the release ran to its end. One that is held keeps
 * the memory of the held stage and of every stage behind it for the life
 * of the process, and returns its stage's number too: the number does not
 * show that such a release ended, and it does not show that native memory
 * was released. A release held at the port's stop behind a refused
 * registration, a refused port's attach or a refused page hold that
 * left the environment live and not ready is no such return: that start
 * ends held and returns KESTRIKE_START_CONTAINED, and the host then wants
 * a reboot by a platform reset. A function whose bus mastering reads off can still hold
 * what a probe programmed into it: a number shows what the function does
 * now, and nothing of what its next user finds programmed. A later start
 * in the process may return KESTRIKE_START_STARTED.
 *
 * The notice of this end also applies to the return of a number with a
 * held release and to what that number shows: the changed call returns 4
 * here even if the arena's release held, and an affected earlier 202
 * need not have read the function at all.
 */
#define KESTRIKE_START_STARTED 3
#define KESTRIKE_START_CONTAINED 4
#define KESTRIKE_START_CONFIG_RECORD 100
/* `nodes` */
#define KESTRIKE_START_CONFIG_DATAPLANE_NODES 101
/* `pools`; kestrike_pool states the least `buffer_len` of each kind */
#define KESTRIKE_START_CONFIG_DATAPLANE_POOLS 102
/* `recovery_us` */
#define KESTRIKE_START_CONFIG_DATAPLANE_RECOVERY 103
/* `teardown_us` */
#define KESTRIKE_START_CONFIG_DATAPLANE_TEARDOWN 104
/* `port` */
#define KESTRIKE_START_CONFIG_DATAPLANE_PORT 105
/*
 * `peers`, also where its count is not that of `clients` or where the port
 * ranges of two peers at one address meet
 */
#define KESTRIKE_START_CONFIG_DATAPLANE_PEERS 106
/* `hugepage_dir` */
#define KESTRIKE_START_CONFIG_DATAPLANE_HUGEPAGE_DIR 107
/* `batch` */
#define KESTRIKE_START_CONFIG_DATAPLANE_BATCH 108
/*
 * `mappings`, also where its lock or its file could not be read, and where
 * the network interface it records is not on `vfio-pci`, shows another
 * device than an ENA by its PCI id, or its `config` does not open
 */
#define KESTRIKE_START_CONFIG_MAPPINGS 109
/* `clients`, the list's count */
#define KESTRIKE_START_CONFIG_CLIENTS 110
/* `principal` */
#define KESTRIKE_START_CONFIG_PRINCIPAL 111
/* a client's `batch`: 1 through 64, and at most `reserve` */
#define KESTRIKE_START_CONFIG_CLIENTS_BATCH 112
/* `reserve` */
#define KESTRIKE_START_CONFIG_DATAPLANE_RESERVE 113
/* a client's `slots` and `window` */
#define KESTRIKE_START_CONFIG_CLIENTS_CAPS 114
/* a client's `fetch_retry_us` */
#define KESTRIKE_START_CONFIG_CLIENTS_FETCH_RETRY_US 115
/* a client's `fetch_attempts` */
#define KESTRIKE_START_CONFIG_CLIENTS_FETCH_ATTEMPTS 116
/* a client's `bootstrap_attempts`: 3 or more */
#define KESTRIKE_START_CONFIG_CLIENTS_BOOTSTRAP_ATTEMPTS 117
/*
 * a client's `bootstrap_retry_us`: zero, or so large that
 * (`bootstrap_attempts` + 1) * `bootstrap_retry_us` passes 64 bits
 */
#define KESTRIKE_START_CONFIG_CLIENTS_BOOTSTRAP_RETRY_US 118
/*
 * `backoff_ceiling_us`: below a client's
 * (`bootstrap_attempts` + 1) * `bootstrap_retry_us`
 */
#define KESTRIKE_START_CONFIG_BACKOFF_CEILING_US 119
/*
 * `silence_floor_us`: below the larger of a client's `fetch_retry_us` and
 * `upload_retry_us`
 */
#define KESTRIKE_START_CONFIG_SILENCE_FLOOR_US 120
/* `metadata_cap` and `body_cap`, both zero */
#define KESTRIKE_START_CONFIG_BODY_CAP 121
/*
 * `entries`, also where the library could not reserve its places for that
 * many entries
 */
#define KESTRIKE_START_CONFIG_ENTRIES 122
/* `engine_bytes` */
#define KESTRIKE_START_CONFIG_DATAPLANE_ENGINE_BYTES 123
/*
 * `slots`: an endpoint of a slot is an index among `clients`, so the number
 * also answers a slot whose endpoint names no client of the record and no
 * peer of `peers`
 */
#define KESTRIKE_START_CONFIG_SLOTS 124
/*
 * `supervisor`: the controller's endpoint id, `controller_endpoint`, is
 * empty, holds a line break, or is too long for the acknowledgement
 * `contained <id>` and its line feed to fit one frame of 4096 bytes
 */
#define KESTRIKE_START_CONFIG_SUPERVISOR 125
/*
 * a client's `fetch_boxes`: below its `fetch_window` as held to 1 through
 * 4096, or the clients' `fetch_boxes` together above the receive pool's
 * count less `reserve`. No number of this list answers a client's
 * `upload_retry_us` of zero: the load passes it, and a start that
 * reaches its driver's stage is refused there, with
 * KESTRIKE_START_STAGE_DRIVER
 */
#define KESTRIKE_START_CONFIG_CLIENTS_FETCH_BOXES 126
/*
 * The polling thread: the operating system refused it, or refused it the
 * block of its three write signals, its core is unreadable, it is allowed
 * a CPU at or above the native environment's limit on a core's number and
 * none below it, or the bring-up's own check refused a `descriptors` or a
 * `batch` of zero ahead of its first stage. Also a host whose posture
 * `no_iommu` does not admit, as the start reads it ahead of its arena: a
 * start admits a guest IOMMU with VFIO out of no-IOMMU mode and, under
 * KESTRIKE_NO_IOMMU_ALLOWED, no guest IOMMU with VFIO in no-IOMMU mode where
 * the kernel moves no huge page by itself: CmaTotal of /proc/meminfo and
 * vm.enable_soft_offline read 0, or the kernel has neither. The number does
 * not tell that refusal from the thread's own.
 */
#define KESTRIKE_START_STAGE_THREAD 200
/* The sixteen stages of the dataplane's bring-up, in the start's order. */
#define KESTRIKE_START_STAGE_ARENA 201
#define KESTRIKE_START_STAGE_ENVIRONMENT 202
#define KESTRIKE_START_STAGE_REGISTRATION 203
#define KESTRIKE_START_STAGE_CALLER_ATTACH 204
#define KESTRIKE_START_STAGE_PORT_ATTACH 205
#define KESTRIKE_START_STAGE_MAP 206
#define KESTRIKE_START_STAGE_VERIFY 207
#define KESTRIKE_START_STAGE_CALLER_CHECK 208
#define KESTRIKE_START_STAGE_VIEW 209
#define KESTRIKE_START_STAGE_HEADER_POOL 210
#define KESTRIKE_START_STAGE_PAYLOAD_POOL 211
#define KESTRIKE_START_STAGE_RECEIVE_POOL 212
#define KESTRIKE_START_STAGE_PORT_START 213
#define KESTRIKE_START_STAGE_STATIONS 214
#define KESTRIKE_START_STAGE_WIRE 215
#define KESTRIKE_START_STAGE_BURST 216
/* The client's memory over the lent arena. */
#define KESTRIKE_START_STAGE_MEMORY 217
/* The request driver with its engine client. */
#define KESTRIKE_START_STAGE_DRIVER 218

/* A presence member's two values. Zero is neither. */
#define KESTRIKE_ABSENT 1
#define KESTRIKE_PRESENT 2

/*
 * How a request ended: an outcome, one byte. An outcome is no wire status:
 * the two are two sets of numbers. Outcome 7 is only for a get the owner
 * refuses under pressure before the engine hands out any bytes, never for a
 * put: a put ends KESTRIKE_OUTCOME_FAILED with the owner's wire status
 * where a conclusive refusal of the owner reaches the client and decides
 * the put ahead of its deadline. The outcomes 3, 6, 7 and 8 are distinct
 * from the wire statuses 3 `Contended` and 7 `RequestPressure`.
 */
/* A get whose bytes arrived whole. */
#define KESTRIKE_OUTCOME_COMPLETE 1
/*
 * A get whose reply returned no live object: the owner's lookup missed, or
 * the owner withheld the hit. It proves neither absence nor deletion.
 */
#define KESTRIKE_OUTCOME_MISSING 2
/* A put the owner published. */
#define KESTRIKE_OUTCOME_PUBLISHED 3
/* An invalidate the owner acknowledged under the session that sent it. */
#define KESTRIKE_OUTCOME_ACKNOWLEDGED 4
/* A put no send call was offered a frame of: not published. */
#define KESTRIKE_OUTCOME_NOT_STARTED 5
/*
 * A get that failed, with no byte; a put the owner settled as not
 * published; an invalidate that may have applied.
 */
#define KESTRIKE_OUTCOME_FAILED 6
/* A get the owner refused under pressure; it may be submitted again later. */
#define KESTRIKE_OUTCOME_PRESSURE 7
/* A put that may be published; the runtime never sends it again. */
#define KESTRIKE_OUTCOME_UNKNOWN 8
/* A request refused at admission with nothing sent. */
#define KESTRIKE_OUTCOME_OWNER_UNAVAILABLE 9
/* The deadline came first; a put or an invalidate may have applied. */
#define KESTRIKE_OUTCOME_EXPIRED 10
/*
 * A get or an invalidate the caller cancelled. No completion that a take
 * or a wait writes carries it: a cancel gives up its ticket's answer, and a
 * later take or wait reads KESTRIKE_TAKEN_GONE.
 */
#define KESTRIKE_OUTCOME_CANCELLED 11
/*
 * A request that had no terminal when its runtime stopped, but for a put
 * that still waited in its entry, which ends KESTRIKE_OUTCOME_NOT_STARTED;
 * a put may be published and an invalidate may have applied.
 */
#define KESTRIKE_OUTCOME_STOPPED 12
/*
 * KESTRIKE_OUTCOME_CONTAINED identifies a request that was pending when
 * its runtime was contained, including a put still waiting in its entry.
 * A put may be published and an invalidate may have applied. A take or a
 * wait writes the outcome in the request's completion. A stop writes the
 * outcome in its report where that stop contained the runtime, or found
 * it contained. The outcome does not say whether the process may end: the
 * table "When the process may end" reads that from the stop's report.
 */
#define KESTRIKE_OUTCOME_CONTAINED 13

/*
 * Why a get, an invalidate, a put, a lend or a rekey was refused: a cause,
 * one byte.
 * A refused call started no request and issued no ticket or loan. Its
 * record is written whole all the same, with the all-zero ticket or loan's
 * token, which names nothing, beside the cause: a caller that keeps a live
 * ticket or token in a record copies it out ahead of using the record
 * again.
 */
/*
 * The handle's table holds no free entry. From a rekey: a request was
 * live, where the result holds a decision, or another rekey holds the
 * runtime's one place for it, where it holds none.
 */
#define KESTRIKE_CAUSE_BUSY 1
/*
 * The call's numbers are not a request: a `low` above `high`, a length
 * above its cap, a put's two lengths that do not sum to the bytes written
 * on its loan, a zero time to live, or a deadline not after the call.
 */
#define KESTRIKE_CAUSE_INVALID 2
/*
 * Admission is closed: the runtime's stop began, or its polling thread
 * unwound outside a turn of its request driver with no stop called and
 * did not park for a function in reach. A park for a function in reach
 * contains the runtime, which then answers KESTRIKE_CAUSE_CONTAINED. The
 * cause says that this call was not admitted, and nothing of the port's
 * stop.
 */
#define KESTRIKE_CAUSE_STOPPED 3
/*
 * KESTRIKE_CAUSE_CONTAINED identifies refusals of get, invalidate, lend,
 * put and rekey on a contained runtime. KESTRIKE_CAUSE_CONTAINED takes
 * precedence over KESTRIKE_CAUSE_STOPPED even if a stop began before
 * containment. The report of kestrike_stop determines whether the
 * process may exit.
 */
#define KESTRIKE_CAUSE_CONTAINED 4

/* What a take or a wait found under a ticket. */
/* The request has no terminal yet; a wait never answers so. */
#define KESTRIKE_TAKEN_PENDING 1
/* The request's one completion, which this call removed and keeps. */
#define KESTRIKE_TAKEN_DONE 2
/*
 * The ticket names no request. The answer tells no ground from another;
 * among them, its completion was taken, it was cancelled, its entry holds
 * a later request, or the ticket never named one.
 */
#define KESTRIKE_TAKEN_GONE 3

/* What a cancel did with its ticket. */
/*
 * The cancel ended nothing: its ticket named no request, as one whose
 * completion was taken or that an earlier cancel ended.
 */
#define KESTRIKE_CANCEL_NOTHING 1
/*
 * This cancel gave up its ticket's answer: an unread completion is
 * discarded, and a later take or wait reads gone. It says nothing of what
 * the request did at the owner: a cancelled put may still publish or have
 * published, and an invalidate that was sent may have applied.
 */
#define KESTRIKE_CANCEL_ENDED 2

/*
 * The bytes of an object's key. A request's key leaves the host in the
 * frames the request sends, and the library tells no key from the
 * principal's credential, which has the same length: the credential is
 * never passed as a key.
 *
 * A fixed hash of a key's bytes chooses the one coverage page of its shard
 * that holds the intervals of the key's invalidates, and a page that fills
 * refuses every put of its keys from then on. The hash spreads the keys over
 * the pages whatever bytes they share. A caller forms a key as a hash of its
 * own name for the object.
 */
#define KESTRIKE_OBJECT_KEY_LEN 32

/* The stages of a release, in the order the one release path runs them. */
#define KESTRIKE_RELEASE_PORT_BACK 1
#define KESTRIKE_RELEASE_CALLER_STOP 2
#define KESTRIKE_RELEASE_PORT_STOP 3
#define KESTRIKE_RELEASE_RECEIVE_POOL 4
#define KESTRIKE_RELEASE_HEADER_POOL 5
#define KESTRIKE_RELEASE_PAYLOAD_POOL 6
#define KESTRIKE_RELEASE_UNDO 7
#define KESTRIKE_RELEASE_PORT_CLOSE 8
#define KESTRIKE_RELEASE_CALLER_DETACH 9
#define KESTRIKE_RELEASE_ENVIRONMENT_FINISH 10
#define KESTRIKE_RELEASE_VIEW_DROP 11
#define KESTRIKE_RELEASE_ARENA_RELEASE 12

/* The kinds of a pool of the arena. */
#define KESTRIKE_POOL_READ_RESPONSE 1
#define KESTRIKE_POOL_RECEIVE_WRITE 2
#define KESTRIKE_POOL_MAINTENANCE 3
#define KESTRIKE_POOL_PACKET_RECEIVE 4
#define KESTRIKE_POOL_PACKET_HEADER 5
#define KESTRIKE_POOL_RESERVATION 6
#define KESTRIKE_POOL_RECEIVE_SMALL 7

/* The hugepage size that backs the arena: 2 MiB or 1 GiB. */
#define KESTRIKE_PAGE_2M 1
#define KESTRIKE_PAGE_1G 2

/* Whether this host may start with no IOMMU. */
#define KESTRIKE_NO_IOMMU_REFUSED 1
#define KESTRIKE_NO_IOMMU_ALLOWED 2

/*
 * The function that maps a key to a slot, by the slot order and count
 * alone, for a get, a put and an invalidate alike: a closed set, of one
 * member. Every client of a service is given the same slot order, count
 * and key function, and nothing on the wire checks any of the three.
 */
/*
 * Byte 0 of the key less 100, wrapping within a byte, modulo the slot
 * count. Bytes 1 to 31 are not read.
 */
#define KESTRIKE_KEY_FUNCTION_KEY_NUMBER 1

/*
 * The supervisor the runtime asks to contain: a closed set of two. A
 * containment is asked where a stop of the port stays unproven, where a
 * watched step of the release passes `teardown_us`, and where a recovery
 * of the port in place passes `recovery_us`. The runtime first ends every
 * request that has no terminal KESTRIKE_OUTCOME_CONTAINED and wakes every
 * caller, and then asks this supervisor on the thread that found the
 * fault. Neither member releases memory or ends the process.
 */
/* It holds the asking thread for the life of the process. */
#define KESTRIKE_SUPERVISOR_PARKING 1
/*
 * It writes one request, `contain <id>` and a line feed, to an external
 * controller that fences and contains this endpoint, and holds each
 * asking thread until it reads the acknowledgement `contained <id>`, and
 * for good where none comes or the channel is lost. The configuration's
 * four members `controller_*` give the channel.
 */
#define KESTRIKE_SUPERVISOR_CONTROLLER 2

/* The most elements a list of the configuration holds. */
#define KESTRIKE_LIST_CAP 65535
/* The most bytes a path of the configuration holds. */
#define KESTRIKE_PATH_CAP 4096
/* The bytes of the principal's credential. */
#define KESTRIKE_KEY_LEN 32

/*
 * One pool of the arena: `count` buffers of `buffer_len` bytes each. A
 * `buffer_len` is a power of two of 4096 or more that divides the size of
 * `page`. One buffer of KESTRIKE_POOL_READ_RESPONSE holds up to 8192 bytes of
 * a put, so its least `buffer_len` is 8192. One of KESTRIKE_POOL_PACKET_RECEIVE
 * holds the frame around them, so its least `buffer_len` is 16384. A body may
 * be shorter than either.
 */
typedef struct kestrike_pool {
	uint32_t kind; /* a KESTRIKE_POOL_* value */
	uint32_t count;
	uint32_t buffer_len;
} kestrike_pool;

/*
 * One peer: its IPv4 address, four octets in network order, and its base UDP
 * port, a number in the host's byte order as the record's `port`, the
 * client's own base port, is: 9000 is written 9000, with no htons, and a
 * program that copies from a sockaddr_in passes ntohs(sin_port). A start
 * takes a base port of 0 through 65528. It refuses one where the eight ports
 * from it pass 65535, and two peers at one address whose eight ports meet:
 * their base ports lie 8 or more apart. So a start does not catch a port that
 * went through htons: on a host whose byte order is little-endian the swap
 * turns all but six of the ports a start takes into a port it takes as
 * well, and but for a port whose two bytes are equal the client then
 * speaks on another port than the caller meant.
 */
typedef struct kestrike_peer {
	uint8_t address[4];
	uint16_t port;
} kestrike_peer;

/*
 * The fetch ladder of a client: a request with no answer is sent again
 * behind `fetch_retry_us`, a wait that doubles up to three times, and ends
 * behind the wait that follows `fetch_attempts` resends in a row with no
 * answer. The four numbers below are the engine's own, stated here for a
 * caller's record.
 *
 * A start judges the two values together. An owner whose volume is slow
 * answers a waiting request when a resend reaches it 100 milliseconds or
 * more behind the request, and that answer restarts the count of
 * resends. A start therefore takes a ladder whose last resend falls due
 * 100 milliseconds and one `fetch_retry_us` behind the request, or later:
 * 15 resends at 1000 microseconds, 7 at 3000, and 3 from 16667 on. It
 * refuses fewer as KESTRIKE_START_CONFIG_CLIENTS_FETCH_ATTEMPTS, so the
 * two least numbers below together are a ladder it refuses. A
 * configuration with fewer resends that an earlier build started is
 * refused here; raise the count to the least for its retry time. A caller
 * that wants a get to end sooner gives it an earlier `deadline_us`.
 */
/* The least `fetch_retry_us` a start takes, in microseconds. */
#define KESTRIKE_FETCH_RETRY_US_MIN 1000
/* The `fetch_retry_us` a product ships, in microseconds. */
#define KESTRIKE_FETCH_RETRY_US_DEFAULT 3000
/* The least `fetch_attempts` a start takes, at a `fetch_retry_us` of 16667 or more. */
#define KESTRIKE_FETCH_ATTEMPTS_MIN 3
/* The `fetch_attempts` a product ships. */
#define KESTRIKE_FETCH_ATTEMPTS_DEFAULT 30

/*
 * The engine's client configuration for one peer. `batch` is 1 through 64
 * and at most the configuration's `reserve`.
 */
typedef struct kestrike_client {
	uint64_t fetch_retry_us;
	uint64_t upload_retry_us;
	uint64_t bootstrap_retry_us;
	uint32_t endpoint;
	uint32_t principal;
	uint32_t slots;
	uint32_t window;
	uint32_t fetch_attempts;
	uint32_t fetch_window;
	uint32_t fetch_boxes;
	uint32_t upload_attempts;
	uint32_t bootstrap_attempts;
	uint32_t batch;
} kestrike_client;

/*
 * One slot: the shard it declares, from 1, and the endpoints that may
 * serve it, each by its index among `clients`, as a list.
 */
typedef struct kestrike_slot {
	const uint32_t *endpoints;
	uint32_t endpoints_count;
	uint32_t shard;
} kestrike_slot;

/*
 * What kestrike_start starts from. The record opens with two head words,
 * its size and the header's ABI version, which KESTRIKE_CONFIG_INIT writes
 * and which stay the first two members in every version. Every other member
 * is the caller's to write, and none has a default.
 *
 * A list is a pointer and a count of at most KESTRIKE_LIST_CAP, a path a
 * pointer and a length of at most KESTRIKE_PATH_CAP bytes with no
 * terminator, and `key`, the principal's credential, points to
 * KESTRIKE_KEY_LEN bytes; it is no object key. A null pointer beside a
 * count or a length of zero is the empty list or path. The library reads
 * each inside the call and keeps no pointer of the record; nothing writes
 * the record, or what its pointers name, while the call runs.
 *
 * `supervisor` is a KESTRIKE_SUPERVISOR_* value. The four members
 * `controller_*` are read only under KESTRIKE_SUPERVISOR_CONTROLLER:
 * `controller_endpoint`, the endpoint's id that the request and the
 * acknowledgement name, `controller_endpoint_len` bytes of UTF-8 with no
 * terminator, of at most KESTRIKE_PATH_CAP; `controller_requests`, an open
 * descriptor the one request is written to; and
 * `controller_acknowledgements`, an open descriptor the frames are read
 * from until the acknowledgement, each a line of at most 4096 bytes with
 * its line feed. The library duplicates the two descriptors inside the
 * call and keeps the duplicates alone: the caller's two stay the caller's
 * behind every answer of the start, and the caller may close them once
 * the call has returned. A duplicate shares its original's open file
 * description, the status flags among them: the two are in blocking mode
 * at the call and stay so, and the caller reads and writes through
 * neither behind the call; a read or a write the channel refuses is a
 * lost channel. The initializer's zero in the two names
 * descriptor 0, so a record that names the controller writes both.
 */
typedef struct kestrike_config {
	uint32_t size;
	uint32_t version;
	const kestrike_pool *pools;
	const uint32_t *nodes; /* memory nodes, each below 1024 */
	const kestrike_peer *peers;
	const uint8_t *hugepage_dir;
	const uint8_t *mappings;
	const uint8_t *key;
	const kestrike_client *clients; /* one for each peer, in order */
	const kestrike_slot *slots; /* in configuration order */
	const uint8_t *controller_endpoint;
	uint64_t batch;
	uint64_t recovery_us;
	uint64_t teardown_us;
	uint64_t engine_bytes; /* the bytes the start may charge */
	uint64_t idle_sleep_us;
	uint64_t backoff_ceiling_us;
	uint64_t silence_floor_us;
	uint32_t pools_count;
	uint32_t nodes_count;
	uint32_t peers_count;
	uint32_t hugepage_dir_len;
	uint32_t mappings_len;
	uint32_t clients_count;
	uint32_t slots_count;
	uint32_t page; /* a KESTRIKE_PAGE_* value */
	uint32_t reserve;
	uint32_t descriptors;
	uint32_t no_iommu; /* a KESTRIKE_NO_IOMMU_* value */
	uint32_t principal;
	uint32_t key_epoch;
	uint32_t entries; /* requests the handle holds at once */
	uint32_t metadata_cap;
	uint32_t body_cap;
	uint32_t key_function; /* a KESTRIKE_KEY_FUNCTION_* value */
	uint32_t supervisor; /* a KESTRIKE_SUPERVISOR_* value */
	uint32_t controller_endpoint_len;
	int32_t controller_requests;
	int32_t controller_acknowledgements;
	uint16_t port;
} kestrike_config;

/*
 * The one initializer of a configuration record: it writes the two head
 * words and zero into every other member. A start from the record as the
 * initializer leaves it returns KESTRIKE_REFUSED until `key`, `page`,
 * `no_iommu`, `key_function` and `supervisor` are written: a null
 * credential and the zero of an enumeration form no configuration.
 */
#define KESTRIKE_CONFIG_INIT                                                   \
	{                                                                      \
		sizeof(kestrike_config), KESTRIKE_ABI_VERSION, 0, 0, 0, 0, 0,  \
			0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,  \
			0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0            \
	}

/*
 * A token names what the library holds for the caller: a slot and the
 * slot's generation. A token is compared by its two members, never by its
 * bytes, and the all-zero token names nothing. A token that names nothing
 * is refused with KESTRIKE_REFUSED.
 */

/* A started runtime, until kestrike_stop spends the token. */
typedef struct kestrike_runtime_token {
	uint32_t slot;
	uint64_t generation;
} kestrike_runtime_token;

/*
 * A runtime's handle, valid from kestrike_handle until the process exits,
 * behind the runtime's stop too.
 */
typedef struct kestrike_handle_token {
	uint32_t slot;
	uint64_t generation;
} kestrike_handle_token;

/*
 * What a start writes. A start that returned KESTRIKE_OK wrote its
 * runtime's token into `runtime`, and `held_present` reads
 * KESTRIKE_ABSENT. A start that returned KESTRIKE_START_CONTAINED wrote no
 * token: `runtime` is all zero, which names nothing, `held_present` reads
 * KESTRIKE_PRESENT, and the first `held_count` places of `held` name the
 * stages of the bring-up the start had completed when the containment was
 * told, in the start's order, each by its KESTRIKE_START_STAGE_* number;
 * a place behind the count reads zero. The process keeps what each of
 * those stages acquired, less what the release gave back, which the
 * record does not tell: it names what may still be held and reports no
 * release. A start that returned any other number wrote nothing.
 */
typedef struct kestrike_start_result {
	kestrike_runtime_token runtime;
	uint32_t held_present;
	uint32_t held_count;
	uint32_t held[16];
} kestrike_start_result;

/*
 * What a stop left. `outcome` reads KESTRIKE_OUTCOME_STOPPED, the outcome
 * the stop gave each request that had no terminal, behind the port's proven
 * stop; a put that still waited in its entry there ended
 * KESTRIKE_OUTCOME_NOT_STARTED instead, in its own completion. `outcome`
 * reads KESTRIKE_OUTCOME_CONTAINED where the release shows no proven stop
 * whose proof the registration accepted, and where the stop returned on a
 * containment's notice: such a stop contained the runtime, or found it
 * contained, and each pending request ended with that outcome.
 * `outcome_present` reads KESTRIKE_PRESENT in every report.
 *
 * `stages_present` tells the two kinds of report apart. Where it reads
 * KESTRIKE_ABSENT the stop read its release: the network function is
 * stopped and the process may end. `held` is then the KESTRIKE_RELEASE_*
 * stage the release is held at, under `held_present`, and a held release
 * keeps the memory of the held stage and of every stage behind it for the
 * life of the process. Where `stages_present` reads KESTRIKE_PRESENT the
 * stop returned on a containment's notice: it joined no thread and read
 * no release, `held_present` reads KESTRIKE_ABSENT, and the process stays
 * alive until the host or the device is confirmed contained from outside.
 * The first `stages_count` places of `stages` then name the stages of the
 * bring-up the start completed, in the start's order, each by its
 * KESTRIKE_START_STAGE_* number: every one of them counts as held, less
 * what a release gave back, which the stop does not learn. A place behind
 * the count reads zero. Nothing is held only where both `held_present` and
 * `stages_present` read KESTRIKE_ABSENT.
 */
typedef struct kestrike_stop_report {
	uint32_t outcome_present;
	uint32_t held_present;
	uint32_t held;
	uint32_t stages_present;
	uint32_t stages_count;
	uint32_t stages[16];
	uint8_t outcome;
} kestrike_stop_report;

/*
 * One snapshot of a runtime's counters. The first two are read at the
 * call: the entries that hold something (a loan, a request, its unread
 * completion, a kept completion, or what a request left to return) and
 * the calls refused for a full table. An entry outside the first count is
 * not thereby free: one whose tickets are spent, and one a stop that gave
 * its outcome discharged with its buffer gone, take no further request.
 * `late_results` counts the results that came too late for their
 * ticket, behind a terminal or a cancel, where a reply of the owner decided
 * them: the table's at the call and the driver's as the last finished
 * turn left it. The members `fetch_*` are the engine's fetch counters. The
 * members `refusals_*` are the request driver's counts of the gets the
 * engine refused at admission: each counts a get once, at its first
 * admission offer that the engine refuses for that member's cause, so a
 * later refusal of that get for that cause adds nothing and one get can
 * count in more than one member. No member tells how many gets waited. Both
 * groups stand as the last finished turn left them; each group is absent
 * until a turn has finished, and an absent group's members read zero and
 * say nothing. `strangers` counts the
 * datagrams of no configured endpoint, which the runtime dropped at its
 * receive and no client saw, as the last finished turn left the count; it
 * reads zero until a turn has finished. Over the native port the count
 * stays zero: the port refuses a frame of a source that is no configured
 * peer at its own frame check and counts it in its own report, which this
 * record does not map, so a zero is no sign that no such frame came.
 * `key_epoch` and `rekeys_decided` are the pair of the last rekey decision
 * that was written, read at the call: the key epoch in force, which is the
 * configuration's `key_epoch` while no rekey committed, and the count of
 * the rekeys a turn claimed and decided, the refused ones among them. A
 * rekey refused or expired with no claim is counted nowhere.
 */
typedef struct kestrike_counters_record {
	uint64_t entries_in_use;
	uint64_t busy;
	uint64_t late_results;
	uint64_t fetch_get_retries;
	uint64_t fetch_ack_retries;
	uint64_t fetch_gap_acks;
	uint64_t fetch_parked_answers;
	uint64_t fetch_reordered;
	uint64_t fetch_dropped;
	uint64_t fetch_data_pressure;
	/*
	 * Gets decided, by the engine's outcome class. A get the engine
	 * completed and the library then ended KESTRIKE_OUTCOME_FAILED, for
	 * fragments whose manifest names allocation zero, counts as complete.
	 */
	uint64_t fetch_complete;
	uint64_t fetch_missing;
	uint64_t fetch_pressure;
	uint64_t fetch_failed;
	uint64_t fetch_incomplete;
	uint64_t fetch_timed_out;
	uint64_t fetch_cancelled;
	uint64_t fetch_session_ended;
	/* Entry k - 1 counts the datagrams taken that carried k GET frames. */
	uint64_t fetch_gets_per_datagram[8];
	/*
	 * A sum, in microseconds and saturating, of the time from each GET's
	 * admission to the poll in which the transport took its first GET frame.
	 */
	uint64_t fetch_first_send_us;
	/*
	 * The times that sum holds, counted by size: bucket k starts at 2^k
	 * microseconds, bucket 0 also counts zero, and the last bucket counts
	 * every time at or above its start.
	 */
	uint64_t fetch_first_sends[24];
	uint64_t refusals_no_session;
	uint64_t refusals_receive_pressure;
	uint64_t refusals_request_pressure;
	uint64_t refusals_unrouted;
	uint64_t strangers;
	uint64_t rekeys_decided;
	uint32_t fetch_present;
	uint32_t refusals_present;
	uint32_t key_epoch;
} kestrike_counters_record;

/* Whether an endpoint's last activating READY named its slot's shard. */
#define KESTRIKE_PEER_UNADMITTED 1
#define KESTRIKE_PEER_ADMITTED 2

/* Where the latest opening of the session with an endpoint stands. */
/* No session was asked for. */
#define KESTRIKE_SESSION_IDLE 1
/* A handshake is under way. */
#define KESTRIKE_SESSION_OPENING 2
#define KESTRIKE_SESSION_ACTIVE 3
/* The last opening ended with no session of its own. */
#define KESTRIKE_SESSION_FAILED 4

/*
 * One configured endpoint's row, as the last finished turn of the polling
 * thread left it. `slot` is the index of the slot the configuration lists
 * the endpoint under. `admitted` is a KESTRIKE_PEER_* value: whether the
 * endpoint's last activating READY named its slot's declared shard, which
 * is what the runtime offers the slot's requests by; it says nothing of
 * whether that session still stands. `fault`, under `fault_present`, is the
 * slot's fault at this endpoint: the shard that READY named in place of the
 * declared one. The endpoint is offered no request while it stands, which
 * is until its next activating READY. `state` is a KESTRIKE_SESSION_* value,
 * where the client's latest opening stands, and `activations` the count of
 * the activating READYs the endpoint's client accepted. `state` does not
 * say whether a session serves, which `active_present` alone shows:
 * KESTRIKE_SESSION_OPENING and KESTRIKE_SESSION_FAILED can stand beside an
 * active session that still serves, and KESTRIKE_SESSION_ACTIVE beside none
 * once that session's send sequence was spent.
 *
 * The members of the active session stand under `active_present` together:
 * `owner_nonce`, the owner's boot nonce, which differs between two boots of
 * one owner; `shard`, the shard its READY named; and its tenure, a
 * generation, an activated epoch and the owner's host identifier. Where
 * the presence member reads KESTRIKE_ABSENT they read zero and say nothing:
 * absence means that the runtime observed no active session, never that the
 * owner sent no READY.
 */
typedef struct kestrike_peer_row {
	uint64_t activations;
	uint64_t tenure_generation;
	uint32_t slot;
	uint32_t admitted; /* a KESTRIKE_PEER_* value */
	uint32_t fault_present;
	uint32_t fault;
	uint32_t state; /* a KESTRIKE_SESSION_* value */
	uint32_t active_present;
	uint32_t shard;
	uint32_t tenure_epoch;
	uint8_t owner_nonce[16];
	uint8_t tenure_host[16];
} kestrike_peer_row;

/*
 * Returns KESTRIKE_ABI_VERSION, or 0, a number no generation holds, where
 * the call panicked. It takes nothing and reads no state.
 */
uint32_t kestrike_version(void);

/*
 * When the process may end. A caller codes one decision behind each return
 * of kestrike_start and of kestrike_stop: whether its process may now end.
 * "Stays alive" reads: until the host or the device is confirmed contained
 * from outside, which no return and no call of this header confirms. A row
 * speaks of its own call alone: a process that made another call of
 * kestrike_start, or has one under way on another thread, may end only
 * where that call's return, or the report of its stop, says so as well,
 * and a caller orders its starts, its retries and its exit against each
 * other itself.
 *
 *   kestrike_start returns
 *     KESTRIKE_OK               the runtime is up, and the process ends
 *                               through kestrike_stop
 *     KESTRIKE_REFUSED,
 *     KESTRIKE_START_CONFIG_*,
 *     KESTRIKE_START_STARTED    as before the call, which took no native
 *                               step. A process that made no earlier start
 *                               may end. Where it made one, that start's
 *                               return, or the report of its stop, says
 *                               it, and a start still under way has said
 *                               nothing yet
 *     KESTRIKE_START_CONFIG_ENTRIES
 *                               the same, under both of its readings: a
 *                               count of entries the client's checks
 *                               refuse, and a count the process could not
 *                               reserve the library's places for. A caller
 *                               cannot tell the two apart, and this call
 *                               did not spend the process's start under
 *                               either
 *     KESTRIKE_START_STAGE_THREAD,
 *     KESTRIKE_START_STAGE_ARENA
 *                               may end: this call did not enter the
 *                               environment's native initialization
 *     KESTRIKE_START_STAGE_ENVIRONMENT
 *                               may end: this call did not enter that
 *                               initialization, or the network function's
 *                               bus mastering read off with no request of
 *                               its own pending: by the library's own
 *                               clear read back where that initialization
 *                               returned and the start then refused its
 *                               environment, with the function's reset
 *                               read back as well where that refusal is
 *                               a page hold that left the environment
 *                               live and not ready, and otherwise by
 *                               reads where the library made no write.
 *                               Where neither
 *                               holds, the call returns
 *                               KESTRIKE_START_CONTAINED
 *
 * NOT KEPT on the end that the notice at
 * KESTRIKE_START_STAGE_ENVIRONMENT names, in the text on the numbers:
 * the permission in this row is not established for a return at that
 * end. This end: the hosted start claimed its function and entered
 * native initialization; its probe ran or may have run, its environment
 * stage returned no environment, no port showed control and no
 * subsequent reset was read back. NOT KEPT here are safe leave on an
 * earlier environment-stage refusal and the promised ordinary refusal
 * when bus mastering reads off and Transactions Pending then reads
 * clear. The changed linked start returns contained instead. Both
 * promises remain owed; no obligation on a contained start is withdrawn.
 * At this end this library's stop check writes nothing to the function.
 * It attempts one read of the command register and, if that read shows
 * bus mastering off, waits for Transactions Pending to read clear. This
 * build retains the boot mark and the mappings' directory lock at this
 * end, even if the release ran to its end. A completed release on the
 * earlier ordinary-refusal path could give back the lock and attempt to
 * lift the mark. An environment-stage number from the earlier library
 * does not distinguish this end from a refusal before native
 * initialization. If this end cannot be ruled out, the same stay-alive
 * rule applies. Keep the process and its remaining memory alive until
 * the host or the device is confirmed contained from outside; the return
 * is not that confirmation. The failed-client history comes from the
 * code and a scripted card, not a run on a device. A refusal before
 * entry into native initialization is unchanged. That notice states the
 * end, both promises and what runs showed.
 *
 *     KESTRIKE_START_STAGE_REGISTRATION through
 *     KESTRIKE_START_STAGE_DRIVER, by their numbers
 *                               may end: the network function's bus
 *                               mastering read off with no request of its
 *                               own pending, by a proven stop of the
 *                               port, by the library's own clear read
 *                               back, or by a read where the library made
 *                               no write. A start that its registration
 *                               or its port's attach refused returns its
 *                               number only behind the function's reset
 *                               as well, read back through a port of
 *                               this start's environment: a clear alone
 *                               returns no such start, and neither does
 *                               a read of a function that no port holds:
 *                               such a start ends held and returns
 *                               KESTRIKE_START_CONTAINED, and the host
 *                               then wants a reboot by a platform reset.
 *                               Where none shows
 *                               it, the call
 *                               returns KESTRIKE_START_CONTAINED
 *     KESTRIKE_START_CONTAINED  stays alive: the hosted client returned
 *                               the start as contained, and `result`
 *                               names the stages it holds
 *     KESTRIKE_PANICKED         stays alive: a panic the library caught
 *
 *   kestrike_stop returns
 *     KESTRIKE_OK, and the report's `stages_present` reads
 *       KESTRIKE_ABSENT         may end, whatever else the report reads:
 *                               the stop read its release, and the
 *                               network function's bus mastering read
 *                               off with no request of its own pending,
 *                               by a proven stop of the port or by the
 *                               library's own clear read back. `held`
 *                               names what the process keeps until it
 *                               ends
 *       KESTRIKE_PRESENT        stays alive: the stop returned on a
 *                               containment's notice, with no release
 *                               read, and `stages` names what the start
 *                               completed
 *     KESTRIKE_REFUSED          as before the call, which stopped nothing
 *     KESTRIKE_PANICKED         stays alive: a panic the library caught
 */

/*
 * Starts the process's hosted client from `config` and writes its runtime's
 * token into `result`, or, where it returns KESTRIKE_START_CONTAINED, the
 * stages the start holds. The start awaits no session with an owner.
 *
 * A `config` that is null or off a word's alignment returns
 * KESTRIKE_REFUSED, ahead of any read: the test is the library's defence
 * for a pointer it cannot trust, and a caller passes a kestrike_config,
 * which has the record's alignment. The library then reads the two head
 * words of `config` first and alone, and compares them ahead of every other
 * refusal. Unless the size equals its own size of the record and the
 * version equals KESTRIKE_ABI_VERSION, it returns
 * KESTRIKE_START_CONFIG_RECORD, whatever `result` is: it has then read
 * nothing else of the record, taken no native step, written nothing and
 * started no thread, and the start is not spent. Behind matching head words
 * a `result` that is null or off its record's alignment, and a `config` off
 * its record's alignment, return KESTRIKE_REFUSED.
 *
 * The process that calls this is not forked from the call until it exits,
 * as the head of this file states; a refusal ahead of any native step, each
 * KESTRIKE_REFUSED and KESTRIKE_START_CONFIG_* among them, begins no such
 * rule. A start that failed behind a native step, a stop that returned and a
 * containment each leave the rule standing.
 *
 * A start whose recorded network interface does not stand on `vfio-pci`
 * or shows another device than an ENA by its PCI id, or whose function's
 * `config` refuses its open, is refused as the
 * mappings', with KESTRIKE_START_CONFIG_MAPPINGS, ahead of any native step
 * and with nothing written to the function.
 *
 * The call returns KESTRIKE_START_CONTAINED, the number 4, where the hosted
 * client returns the start as contained, and writes into `result` the
 * stages the start holds and no token. One such
 * start ends at or behind the
 * environment's native initialization with no stop of a port proven, and the
 * network function is not shown stopped: its bus mastering off and, read
 * behind that, no request of its own pending. Where a port of the
 * start's environment holds the function, the library clears its bus
 * mastering through the function's command register, once, and reads the
 * clear back; where none does, it writes nothing and reads that register
 * once. Behind either it reads the function's Transactions Pending bit
 * until it reads clear, at most 100 times, 10 ms apart. Inside the
 * release of a start that its registration or its port's attach refuses,
 * or whose environment a refused page hold left live and not ready,
 * it then resets the function through that port and reads the reset
 * back, ahead of everything the release gives back: a clear alone
 * returns no such start, and a function that is quiet and has no port
 * returns none either. Such a start ends held, and the host then wants
 * a reboot by a platform reset. Where bus
 * mastering is not shown off, or that bit stays set or cannot be read, or
 * that reset is not shown, as where no port of the start's environment
 * holds the function, a
 * thread of the library's
 * own tells the containment and parks for the life of the process, and the
 * call returns on that notice and joins nothing. Ahead of the park that
 * thread attempts one
 * line on the error stream, at most once, `kestrike: the client's network
 * function may still reach memory: no stop of its port is proven, and the
 * function is not shown stopped, which takes its bus mastering off and no
 * request of its own pending; custody stays held until the host is
 * contained`, in the same words where no clear was made, where a clear
 * was made and is not shown, where bus mastering was shown off and a
 * request of the function's own stayed pending or could not be read, and
 * where a refused start's release showed the function stopped and did not
 * show its reset. The
 * attempt is skipped where that thread cannot first block the three
 * signals such a write can raise: SIGXFSZ and SIGPIPE, whose default
 * action would end the process there, and SIGTTOU, whose default action
 * would stop it where the line goes to a terminal that has TOSTOP set and
 * the process runs in that terminal's background. A stream that does not
 * take the line gets no second attempt. The same attempt writes a second
 * line behind the first,
 * `kestrike: SIGKILL, another fatal signal or a unit's stop timeout ends
 * this custody, and none of them proves the device contained`. Ahead of the
 * attempt, and where the attempt is skipped, the thread sets the action of
 * SIGINT, SIGHUP and SIGQUIT to ignore for the whole process, over an
 * action the program set, so none of the three ends the parked process.
 * The device may still
 * reach memory
 * the process hands back at its exit, so the process is to stay alive until
 * the host or the
 * device is confirmed contained from outside. The call returns
 * KESTRIKE_START_CONTAINED the same way where the hosted client's
 * supervisor, the one `supervisor` names, is
 * asked to contain the start's release: where
 * the port's stop itself stays unproven, or where a step of the release
 * passed the teardown watchdog's deadline. That binds the process the same
 * way, also where the controller supervisor read its acknowledgement and
 * the release then ran on.
 *
 * The contained result and the duties on receipt of 4 are KEPT. NOT KEPT
 * at the end named at KESTRIKE_START_STAGE_ENVIRONMENT are safe leave on
 * the earlier environment-stage refusal and the promised ordinary
 * refusal on quiet readings. This end: the hosted start claimed its
 * function and entered native initialization; its probe ran or may have
 * run, its environment stage returned no environment, no port showed
 * control and no subsequent reset was read back. The changed linked
 * start returns contained instead. Both promises remain owed; no
 * obligation on a contained start is withdrawn. If this end cannot be
 * ruled out, keep the process and its remaining memory alive until the
 * host or the device is confirmed contained from outside. The return is
 * not confirmation. The failed-client history comes from the code and a
 * scripted card, not a run on a device. The library also contains a
 * start at that end, even where bus mastering reads off and Transactions
 * Pending then reads clear: no port of its environment shows control and
 * no subsequent reset is read back. At this end this library's stop
 * check writes nothing to the function. It attempts one read of the
 * command register and, if that read shows bus mastering off, waits for
 * Transactions Pending to read clear. The call returns on the
 * containment notice and joins nothing. This build retains the boot mark
 * and the mappings' directory lock at this end, even if the release ran
 * to its end. The contained result names the stages completed when
 * containment was told; it does not report what a release already gave
 * back. The process keeps what remains. The result proves neither that
 * the arena is still mapped nor that a port's stop stage ran. The host
 * remains under the containment escalation, for the platform-reset
 * recovery, with no timeout authorizing process exit. A start that did
 * not enter native initialization keeps its return. The notice at
 * KESTRIKE_START_STAGE_ENVIRONMENT states the end, both promises and
 * what runs showed.
 *
 * Returns KESTRIKE_REFUSED for a record that holds, beside a count or a
 * length above zero, a null list or path or a list off its element's
 * alignment, a slot's list of endpoints among the lists; a null `key`; a
 * count or a length above its cap, or the slots' counts of endpoints
 * together above KESTRIKE_LIST_CAP; a node of
 * 1024 or more; a `batch` or an `engine_bytes` that fits no size; a
 * number that is no member of its enumeration; or, under
 * KESTRIKE_SUPERVISOR_CONTROLLER, a `controller_endpoint` that is null
 * beside a length above zero, longer than KESTRIKE_PATH_CAP or no UTF-8,
 * or a descriptor of the two that is not open or that the process cannot
 * duplicate. Else a start error's number.
 */
int32_t kestrike_start(const kestrike_config *config,
		       kestrike_start_result *result);

/*
 * Stops the runtime, which spends `runtime`, and writes what the stop left
 * into `report`. A second stop of one runtime is refused, at once: the
 * token is spent ahead of the stop's own work, so a refused stop does not
 * show that admission has closed. Only the stop that returned its report
 * shows it. The call returns behind the release, or on the notice of a
 * containment, and writes its report either way: the report says what
 * that return means, not the return. Admission is closed. The
 * requests that had no terminal were given the report's `outcome`:
 * KESTRIKE_OUTCOME_STOPPED behind the port's proven stop, and
 * KESTRIKE_OUTCOME_CONTAINED where the release shows no proven stop of
 * the port and where the call returned on a containment's notice. Behind
 * the release `stages_present` reads KESTRIKE_ABSENT, and what the native
 * release still holds follows `held_present`
 * and `held`, whether or not a handle was asked. A handle that was asked
 * keeps the runtime's completion table and its entries' buffers allocated
 * until the process ends, whatever the report reads. Such a report says
 * that the network function is stopped and the process may end; `held`
 * names what the process keeps until then.
 *
 * On the notice of a containment the call returns KESTRIKE_OK with the
 * token spent and a report whose `stages_present` reads KESTRIKE_PRESENT:
 * it read no release, `held_present` reads KESTRIKE_ABSENT, and `stages`
 * names the stages the start completed, each of which counts as held. It
 * does so in three cases. The first is the
 * supervisor's containment: the hosted client's supervisor, the one the
 * configuration's `supervisor` names, holds the
 * polling thread behind an unproven stop of the port, or holds the
 * teardown watchdog's thread where a step of the release passed its
 * deadline, which can stand behind a proven stop of the port, or holds the
 * recovery watchdog's thread where a recovery of the port in place passed
 * its own deadline. The second is the function in reach: the polling
 * thread tells the containment and parks because the network function
 * could not be shown stopped, its bus mastering off and no request of its
 * own pending, behind a release with no proven stop of the port, or where
 * the polling thread unwound outside a turn and shows no release. In these
 * two cases the parking thread sets the action of SIGINT, SIGHUP and SIGQUIT
 * to ignore for the whole process, as the head of this file states. The
 * third is a turn's unwind: a turn of the polling thread's request driver
 * panicked, and the polling thread caught the unwind and contained the
 * runtime, with no supervisor asked and no thread parked. Its release
 * then runs, each stage behind the port's proven stop, and the call
 * returns on the notice all the same, whether that release has run to
 * its end or not. The
 * call returns so as well on a runtime that was contained before it.
 * Behind each the process stays alive until the host or the device is
 * confirmed contained from outside.
 *
 * A program ends through this call: the library stops no runtime at the
 * process's exit.
 */
int32_t kestrike_stop(kestrike_runtime_token runtime,
		      kestrike_stop_report *report);

/*
 * Writes the token of the handle of `runtime` into `handle`. Every call for
 * one runtime writes the same token, which any thread may use. A stopped
 * runtime is refused: a program takes the handle ahead of the stop.
 */
int32_t kestrike_handle(kestrike_runtime_token runtime,
			kestrike_handle_token *handle);

/*
 * Writes the time on the runtime's one monotonic clock into `now_us`, in
 * microseconds since the runtime's start. It stays readable behind a stop.
 */
int32_t kestrike_now_us(kestrike_handle_token handle, uint64_t *now_us);

/*
 * Writes one snapshot of the counters into `record`. `size` is the caller's
 * sizeof(kestrike_counters_record): unless it equals the library's own size
 * of the record, the call returns KESTRIKE_REFUSED and writes nothing. The
 * counters stay readable behind a stop.
 */
int32_t kestrike_counters(kestrike_handle_token handle, uint32_t size,
			  kestrike_counters_record *record);

/*
 * Writes into `count` the count of the rows the runtime holds: one for each
 * configured endpoint once a turn of the polling thread has finished, and 0
 * until then. Where `capacity` holds that many it writes one row for each
 * endpoint into `rows`, in configuration order; where `capacity` is smaller
 * it writes the count and no row, and a caller calls again with an array
 * that holds the count. `size` is the caller's sizeof(kestrike_peer_row):
 * unless it equals the library's own size of a row, the call returns
 * KESTRIKE_REFUSED and writes nothing. It returns the same, with nothing
 * written, for a `count` that is null or off its alignment, for a `rows`
 * that is null or off a row's alignment beside a `capacity` above zero, and
 * for a token that names no handle. A `capacity` of zero reads the count
 * alone, whatever `rows` is. The library copies each row once, inside the
 * call, and keeps no pointer of the array. It writes the rows while it
 * holds the lock of the polling thread's report, which each turn of that
 * thread takes: a caller passes an array whose pages it has written, so
 * the copy first touches no page under that lock. The rows stay readable
 * behind a stop.
 */
int32_t kestrike_counters_peers(kestrike_handle_token handle, uint32_t size,
				kestrike_peer_row *rows, uint32_t capacity,
				uint32_t *count);

/*
 * One request of a handle: the entry that holds it and the entry's
 * generation at its submit. A ticket is compared by its two members, never
 * by its bytes: the record holds padding between them. No ticket a runtime
 * issues is all zero, and the all-zero ticket names no request. A ticket is
 * used with the handle that issued it alone and inside the run that issued
 * it: the library tells no issuer, and a ticket carried from another run
 * or another process can match a request of this one. A request keeps its
 * entry until a take or a wait reads its completion and
 * kestrike_completion_release names its ticket, or until a cancel gives it
 * up: a ticket a program lets go keeps its entry behind the request's
 * deadline and behind the runtime's stop too, and a program that lets its
 * tickets go reads KESTRIKE_CAUSE_BUSY, while admission is open, once they
 * fill the handle's entries.
 */
typedef struct kestrike_ticket {
	uint32_t entry;
	uint64_t generation;
} kestrike_ticket;

/*
 * One lent buffer of a handle, from kestrike_lend until kestrike_lent_put
 * or kestrike_lent_release spends the token. It is compared by its two
 * members, the all-zero token names nothing, and a spent token names
 * nothing again. One thread at a time uses a loan: a call that names a loan
 * another call is writing is refused, and that refusal spends nothing, so
 * the loan still owes its put or its release. A loan's token is used with
 * the handle that issued it alone and inside the run that issued it, as a
 * ticket is: the library tells no issuer.
 */
typedef struct kestrike_loan_token {
	uint32_t slot;
	uint64_t generation;
} kestrike_loan_token;

/*
 * What a get, an invalidate and a put answer. `ticket` stands where
 * `ticket_present` reads KESTRIKE_PRESENT. Where it reads KESTRIKE_ABSENT
 * the call was refused for `cause`, a KESTRIKE_CAUSE_* value, started no
 * request, and the ticket names nothing; `cause` reads zero beside a
 * ticket. `attempted_us` is the handle's read of the runtime's clock for
 * the call, for a put its lend's: the read stands behind the library's
 * checks of the call's arguments and its lookup of the token, which may
 * wait on the library's lock. The deadline is judged at the handle's read
 * of that clock for the submitting call, which for a get and an invalidate
 * is the read `attempted_us` reports and for a put is a later one, at the
 * put: so, while admission is open, a put made at or after its deadline is
 * refused as invalid, also where its stamp stands ahead of the deadline.
 * Behind a stop a put is refused as stopped, and on a contained runtime
 * as contained, whatever its deadline. Its stamp is its lend's in either
 * case.
 */
typedef struct kestrike_submit_result {
	kestrike_ticket ticket;
	uint64_t attempted_us;
	uint32_t ticket_present;
	uint8_t cause;
} kestrike_submit_result;

/*
 * What a lend answers. `loan` stands where `loan_present` reads
 * KESTRIKE_PRESENT. Where it reads KESTRIKE_ABSENT the lend was refused for
 * `cause`, a KESTRIKE_CAUSE_* value, at `attempted_us`, the handle's read
 * of the runtime's clock for the lend, which stands behind the library's
 * check of `result` and its lookup of the token, as a submit's does, and
 * `loan` names nothing; `cause` and `attempted_us` read zero beside a loan.
 */
typedef struct kestrike_lend_result {
	kestrike_loan_token loan;
	uint64_t attempted_us;
	uint32_t loan_present;
	uint8_t cause;
} kestrike_lend_result;

/*
 * What a put states beside its loan. `key` points to
 * KESTRIKE_OBJECT_KEY_LEN bytes. `metadata_len` and `body_len` sum to
 * exactly the bytes written on the loan, metadata first: the put publishes
 * all of them and no others. That check holds the sum alone and does not
 * see the two lengths passed in each other's place: such a put is refused
 * as invalid where a length then passes its own cap, and where both fit no
 * check of the put sees the swap. `ttl_ms` is the
 * time to live in milliseconds and is not zero. `intended_us` is the
 * caller's own instant, carried to the completion unread, and `deadline_us`
 * an instant on the runtime's clock behind the call.
 *
 * `version` is the cache version of the bytes: the number the caller's
 * source gives the state of the object that the bytes were read from,
 * taken in one snapshot with them. The caller counts a key's versions from
 * 1 and raises the number with each change of the object. The owner holds
 * a put's version against the intervals of the key's invalidates and
 * compares it with no stored object: a put the owner publishes replaces
 * the key's object whatever version that object carries, a higher one
 * among them. A late put of bytes read earlier therefore replaces newer
 * ones and ends KESTRIKE_OUTCOME_PUBLISHED. An invalidate alone keeps a
 * version out, and a caller counts on it from that invalidate's
 * KESTRIKE_OUTCOME_ACKNOWLEDGED on, as kestrike_invalidate states.
 */
typedef struct kestrike_put {
	const uint8_t *key;
	uint64_t version;
	uint64_t intended_us;
	uint64_t deadline_us;
	uint32_t metadata_len;
	uint32_t body_len;
	uint32_t ttl_ms;
} kestrike_put;

/*
 * Each row pairs a completion's wire `status` number with its engine name.
 *
 *    1  Missing
 *    2  Expired
 *    3  Contended
 *    4  LeasePressure
 *    5  ObjectPressure
 *    6  ReceivePressure
 *    7  RequestPressure
 *    8  RetransmissionPressure
 *    9  StoragePressure
 *   10  ReadOpsPressure
 *   11  TooLarge
 *   12  ClockUnavailable
 *   13  Closed
 *   14  DeviceError
 *   15  Short
 *   16  IntegrityError
 *   17  TimedOut
 *   18  Cancelled
 *   19  OwnerUnavailable
 *   20  SessionMismatch
 *   21  ConflictingRequest
 *   22  CounterExhausted
 *   23  InvalidRequest
 *   24  UnknownOutcome
 *   25  InProgress
 *   26  PermissionDenied
 *   27  AttemptExhausted
 *   28  ConflictingData
 *   29  Held
 *   30  Covered
 */

/*
 * One request's completion: its one answer.
 *
 * `outcome` is a KESTRIKE_OUTCOME_* value. `bytes` points to a complete
 * get's bytes, `metadata_len` of metadata and then `body_len` of body, one
 * copy of what the wire carried; under every other outcome, and for a
 * complete object with no byte, both lengths are zero and `bytes` is null.
 * The pointer is valid from the kestrike_take or the kestrike_wait that
 * wrote it until kestrike_completion_release names this completion's
 * ticket, behind the runtime's stop too, and no longer: a caller copies
 * what it keeps. The library copies no byte of a get for the caller.
 *
 * Four members can be absent, each under a presence member, and an absent
 * one reads zero and says nothing: absence means the driver did not observe
 * the fact, never that the owner gave no status or sent no reply, and the
 * number zero never marks it. `status` is the wire status the terminal
 * carries, of a get that ended KESTRIKE_OUTCOME_PRESSURE or
 * KESTRIKE_OUTCOME_FAILED and of a put that ended KESTRIKE_OUTCOME_FAILED,
 * whose status is the owner's. `endpoint` is the index of the peer whose
 * reply decided the request; endpoint 0 is a peer. `allocation` is the
 * manifest's allocation of a complete get; a complete get of an object with
 * no byte has no observed allocation, so the member is absent there, which
 * does not say that the owner allocated nothing. `admitted_us` is the time
 * of the turn in which the client's engine admitted the request.
 *
 * The instants are microseconds on the runtime's clock, but `intended_us`,
 * the caller's own as the submit gave it: `attempted_us` the handle's read
 * of its clock for the submitting call, behind that call's checks and its
 * lookup of the token, for a put its lend's; `decided_us` the deciding turn, or
 * the clock read of the take, the wait, the stop, the containment or the
 * start of a turn that wrote the terminal, never a copy of the deadline;
 * `end_us` the clock read behind the deciding turn, and the same read as
 * `decided_us` where one of those five wrote the terminal.
 */
typedef struct kestrike_completion {
	const uint8_t *bytes;
	uint64_t allocation;
	uint64_t intended_us;
	uint64_t attempted_us;
	uint64_t admitted_us;
	uint64_t decided_us;
	uint64_t end_us;
	uint32_t metadata_len;
	uint32_t body_len;
	uint32_t endpoint;
	uint32_t status_present;
	uint32_t endpoint_present;
	uint32_t allocation_present;
	uint32_t admitted_present;
	uint16_t status;
	uint8_t outcome;
} kestrike_completion;

/*
 * What a take or a wait found: `state` is a KESTRIKE_TAKEN_* value, and
 * `completion` says something only under KESTRIKE_TAKEN_DONE. Under the
 * other two its presence members read KESTRIKE_ABSENT and every other
 * member zero.
 */
typedef struct kestrike_taken {
	kestrike_completion completion;
	uint32_t state;
} kestrike_taken;

/*
 * The request calls. Each takes the handle's token and returns
 * KESTRIKE_REFUSED, with nothing written and nothing changed, for a token
 * that names no handle and for an out-parameter that is null or off its
 * type's alignment. What the hosted client itself refuses reads as a cause
 * in the call's result, with KESTRIKE_OK returned. A contained runtime
 * refuses a get, an invalidate, a lend, a put and a rekey with
 * KESTRIKE_CAUSE_CONTAINED. A call waits for a lock
 * alone, whose sections are bounded; kestrike_wait and kestrike_rekey
 * alone block: a wait sleeps
 * no longer than to its request's deadline, where it writes the request's
 * terminal itself, and returns once its thread runs behind that, and a
 * rekey returns at its own deadline at the latest. A deadline
 * is an instant on the runtime's clock, formed from kestrike_now_us, never
 * a duration.
 *
 * What a call reads through a pointer, the KESTRIKE_OBJECT_KEY_LEN bytes of
 * a key, a kestrike_put with its key and the `len` bytes of a write, is
 * initialized and readable over its whole extent in one allocation, stands
 * apart from the storage the call writes, and is written by nothing while
 * the call runs. The library may read all of it also where it refuses the
 * call: a put's record whole, every member, ahead of its check of the
 * record's key, and a write's whole `len` whatever its tokens name. A null
 * key, a `put` that is null or off its record's alignment, and a null
 * `bytes` beside a `len` above zero are refused as each call states, and a
 * `len` of zero reads nothing, whatever `bytes` is. An out-parameter's
 * storage need not be initialized: the library only writes it.
 */

/*
 * Submits a get of the object under the KESTRIKE_OBJECT_KEY_LEN bytes at
 * `key`, under the configuration's two caps. A null `key` is refused.
 */
int32_t kestrike_get(kestrike_handle_token handle, const uint8_t *key,
		     uint64_t intended_us, uint64_t deadline_us,
		     kestrike_submit_result *result);

/*
 * Submits an invalidate of the cache versions `low` through `high` of the
 * object under the KESTRIKE_OBJECT_KEY_LEN bytes at `key`. A null `key` is
 * refused.
 *
 * An invalidate the owner newly holds removes the key's object where its
 * version is 0 or at or below `high`, leaves one at a higher version that
 * the key's fences still admit, and fences the interval: the owner refuses
 * each later put of the key at a version from `low` through `high`, and at
 * version 0, and such a put ends KESTRIKE_OUTCOME_FAILED with wire
 * status 30 where the refusal decides it ahead of its deadline.
 * KESTRIKE_OUTCOME_ACKNOWLEDGED
 * is the one outcome that shows the owner applied the invalidate, and an
 * acknowledged interval stays fenced behind a restart of the owner and
 * behind a takeover. A fenced interval stays fenced for good, so a caller
 * invalidates no version above the one that a change of the object
 * replaces. An interval whose `high` is UINT64_MAX fences every version
 * from its `low` up: with a `low` of 0 or 1 it ends the caching of the key
 * for good.
 *
 * A sent invalidate ends KESTRIKE_OUTCOME_FAILED where its session ends at
 * the client ahead of its receipt: a later session becomes active, or the
 * shard's route leaves the session's tenure, as behind the owner's answer
 * that names a later tenure. No receipt follows. The owner whose tenure
 * ended wrote the purge or dropped it, so it may have applied, and the
 * caller submits it again at once. KESTRIKE_OUTCOME_EXPIRED says that the
 * deadline came first: the purge may never have left, the owner may hold it
 * or may have dropped it, or the owner may be gone; the caller submits it
 * again within its own bound. Under either outcome the client sends no
 * invalidate again by itself. An invalidate never ends
 * KESTRIKE_OUTCOME_UNKNOWN: that is a put's outcome, for an object that may
 * be published and that the caller reconciles before it puts again.
 */
int32_t kestrike_invalidate(kestrike_handle_token handle, const uint8_t *key,
			    uint64_t low, uint64_t high, uint64_t intended_us,
			    uint64_t deadline_us,
			    kestrike_submit_result *result);

/*
 * Reserves one entry of the handle and lends its buffer for a put's bytes,
 * with no ticket. The loan names no key and starts nothing a get can join.
 * It holds its entry until kestrike_lent_put or kestrike_lent_release
 * spends it: a loan let go keeps the entry until the process exits.
 */
int32_t kestrike_lend(kestrike_handle_token handle,
		      kestrike_lend_result *result);

/*
 * Copies the `len` bytes at `bytes` into the loan's buffer behind what the
 * loan already holds, metadata first and then the body, and writes into
 * `written` the bytes the loan then holds, counted from zero at the lend:
 * the count its put's two lengths sum to. This is the one copy a caller's
 * calls make of a put's bytes, and it runs outside the library's locks;
 * the polling thread then copies each fragment it sends from the entry's
 * buffer into a slot the device reads. Returns KESTRIKE_REFUSED, with
 * nothing copied, for bytes that pass the room left of the metadata cap
 * plus the body cap, for a null `bytes` beside a `len` above zero, for a
 * loan's token that names nothing, and for a loan another call is writing.
 * A refused write spends nothing: the loan stands as it stood and still
 * owes its put or its release. The `len` bytes at `bytes` are readable
 * whole also where the write is refused for its size or for a token that
 * names nothing, and a `len` of zero reads nothing. The library reads the
 * bytes inside the call and keeps no pointer to them.
 */
int32_t kestrike_lent_write(kestrike_handle_token handle,
			    kestrike_loan_token loan, const uint8_t *bytes,
			    uint32_t len, uint64_t *written);

/*
 * Submits a put of the bytes written on `loan` as `put` states it, and
 * spends the loan's token. A put the hosted client refuses, which reads as
 * a cause in `result`, has spent the loan too and returned its entry, and
 * the bytes written into it are gone. A loan lent ahead of the runtime's
 * stop stays valid, and its put is refused KESTRIKE_CAUSE_STOPPED. A loan
 * lent ahead of a containment stays valid as well, and its put is refused
 * KESTRIKE_CAUSE_CONTAINED. Returns
 * KESTRIKE_REFUSED, with the loan as it stood, for a `put` that is null or
 * off its record's alignment, a null key, a loan's token that names nothing
 * and a loan another call is writing.
 */
int32_t kestrike_lent_put(kestrike_handle_token handle,
			  kestrike_loan_token loan, const kestrike_put *put,
			  kestrike_submit_result *result);

/*
 * Returns a loan that was never put: spends its token and frees its entry.
 * Returns KESTRIKE_REFUSED for a token that names no loan, a spent one
 * among them: a loan is released or put once. It returns the same for a
 * loan another call is writing, which that refusal does not spend.
 */
int32_t kestrike_lent_release(kestrike_handle_token handle,
			      kestrike_loan_token loan);

/*
 * Reads and removes the completion of `ticket`'s request without waiting,
 * and writes what it found into `taken`. At or after the request's
 * deadline, with no terminal written, it writes the terminal and returns
 * it: KESTRIKE_OUTCOME_EXPIRED, or KESTRIKE_OUTCOME_NOT_STARTED for a put
 * that still waits in its entry. A program treats each expired put as
 * possibly published. A completion it found is kept, with its entry and
 * its bytes, until kestrike_completion_release names `ticket`. A ticket
 * that names no request reads KESTRIKE_TAKEN_GONE. A completion that a
 * containment ended reads KESTRIKE_OUTCOME_CONTAINED and is kept until
 * its release as any other.
 */
int32_t kestrike_take(kestrike_handle_token handle, kestrike_ticket ticket,
		      kestrike_taken *taken);

/*
 * Blocks until `ticket`'s request has its terminal or reaches its deadline,
 * then answers as kestrike_take does; it never writes
 * KESTRIKE_TAKEN_PENDING. A stop that gave its outcome, a containment and
 * a cancel of the request wake it. A wait that a containment woke writes
 * the completion with KESTRIKE_OUTCOME_CONTAINED, as kestrike_take does; a
 * stop whose report holds that outcome is such a containment. The
 * runtime's polling thread makes the wake of a caller that slept for its
 * completion, at the end of the turn that published it, and every other
 * request of the runtime waits for that wake. A caller that polls
 * kestrike_take spares itself its own wake and not another caller's. A
 * program held to the product's latency has every caller of the runtime
 * poll kestrike_take, on every thread that uses the runtime's handle. A
 * caller that must sleep polls kestrike_take up to a bound of its own and
 * then calls kestrike_wait. A caller that polls and never waits polls up to
 * the request's deadline, where the take writes the terminal: a get that
 * ends there is one its own wait ended, which kestrike_cancel tells from a
 * cancelled one.
 */
int32_t kestrike_wait(kestrike_handle_token handle, kestrike_ticket ticket,
		      kestrike_taken *taken);

/*
 * Cancels `ticket`'s request and writes into `ended` a KESTRIKE_CANCEL_*
 * value: whether this call gave up the ticket's answer. A cancel that did
 * discards an unread completion, so a later take or wait reads gone: no
 * take follows a cancel. It says nothing of the request's effect at the
 * owner: a cancelled put may still publish or have published, and an
 * invalidate that was sent may have applied.
 *
 * The client reads silence of the owner from a get whose first frame was
 * sent and that its own wait ends, at its deadline or at the end of its
 * fetch ladder, and from a put that a send call was offered a frame of and
 * that no reply of the owner settled, which ends KESTRIKE_OUTCOME_UNKNOWN
 * or, at its deadline, KESTRIKE_OUTCOME_EXPIRED, each with zero datagrams
 * of the owner accepted since its admission. That silence opens a
 * session again behind a restart of the owner in place. A get that a
 * cancel ends ahead of its wait enters that reading from one boundary on,
 * the configuration's `silence_floor_us`: where a frame of the get was
 * sent in a turn ahead of the one that takes the cancel, and the turn
 * that takes the cancel comes at or past one floor behind the get's
 * admission, it reads as a get its own wait ended at that instant. A get
 * that a cancel ends sooner is left out, also where a frame of it was
 * sent. A program that cancels every get sooner than three retry
 * intervals, three times the larger of `fetch_retry_us` and
 * `upload_retry_us` and 9 ms under the shipped values, as 5 ms behind the
 * submit, can therefore stay on the session of the owner that left, for
 * as long as it cancels so: its later gets draw no answer, and each of its
 * invalidates whose deadline is shorter than those three retry intervals
 * ends KESTRIKE_OUTCOME_EXPIRED. A get, a put or a sent invalidate that
 * waits three retry intervals with zero datagrams of the owner accepted
 * since its admission has the client ask its owner which tenure holds the
 * shard, and an answer that names a later tenure opens a session too.
 * Where no such answer comes, the floor is the boundary. A caller gives
 * each get the deadline it is willing to wait and lets the get end there.
 */
int32_t kestrike_cancel(kestrike_handle_token handle, kestrike_ticket ticket,
			uint32_t *ended);

/*
 * Releases the completion that a take or a wait kept under `ticket`: the
 * caller's hold of its entry ends, and the completion's `bytes` are dead
 * from this call on. The entry takes a request again once the polling
 * thread owes it nothing more and its buffer is back, so while the runtime
 * serves the count of entries in use need not fall with a release. The
 * entry of a request the polling thread still held at a stop takes no
 * further request. A stop that gave its outcome discharges such a request:
 * its entry leaves the count once the stop has returned and the completion
 * is released, whichever comes later. Behind a containment
 * the entry stays counted. Returns KESTRIKE_REFUSED for a ticket that keeps
 * no completion, a released one among them: a completion is released once.
 * A completion never released keeps its entry until the process exits. The
 * calls that name one ticket are the caller's to order: a release beside a
 * take or a wait of the same ticket can end the bytes that call's record
 * names, and KESTRIKE_TAKEN_GONE from a take says nothing of whether a
 * release would answer at that moment.
 */
int32_t kestrike_completion_release(kestrike_handle_token handle,
				    kestrike_ticket ticket);

/*
 * How a rekey ended. A turn of the polling thread claims a rekey and
 * decides it; a result of a claimed rekey carries its decision, and a
 * result of one no turn claimed carries none and is counted nowhere.
 */
/* Claimed: every endpoint's client holds the new key, and every session ended. */
#define KESTRIKE_REKEY_DONE 1
/*
 * No key and no session changed, for the result's `cause`. Claimed, with a
 * decision: KESTRIKE_CAUSE_BUSY, a request was live. Not claimed, with no
 * decision: KESTRIKE_CAUSE_BUSY, another rekey holds the runtime's one
 * place for it, from its call until its answer; KESTRIKE_CAUSE_STOPPED or
 * KESTRIKE_CAUSE_CONTAINED, admission was closed ahead of a claim. The
 * counters' `busy` counts none of these.
 */
#define KESTRIKE_REKEY_REFUSED 2
/* Claimed: `key_epoch` is the epoch in force; nothing changed. */
#define KESTRIKE_REKEY_SAME_EPOCH 3
/*
 * Claimed: a boot nonce was not drawn, or was zero or equal to another
 * endpoint's; nothing changed.
 */
#define KESTRIKE_REKEY_DRAW 4
/*
 * Not claimed: no turn claimed the rekey by `deadline_us`, and it never
 * starts. A deadline not after the call reads so, behind the refusals of
 * a closed admission and of another rekey's place.
 */
#define KESTRIKE_REKEY_EXPIRED 5
/*
 * Claimed: the caller had no decision by its deadline, or the runtime was
 * contained first. The caller reads kestrike_counters: `rekeys_decided`
 * below `decision`, the decision is not written yet; equal, `key_epoch` is
 * in force behind this decision; above, a later decision was written too,
 * and only the key epoch now in force is known, not whether this rekey
 * committed. Behind a containment the decision is never written, though
 * every client can hold the new key.
 */
#define KESTRIKE_REKEY_UNKNOWN 6

/*
 * What a rekey answers. `result` is a KESTRIKE_REKEY_* value. `cause`, a
 * KESTRIKE_CAUSE_* value, stands where `cause_present` reads
 * KESTRIKE_PRESENT, which it does under KESTRIKE_REKEY_REFUSED alone, and
 * reads zero beside every other result. `decision` stands where
 * `decision_present` reads KESTRIKE_PRESENT, which it does for each
 * result of a claimed rekey: the value the counters' `rekeys_decided`
 * takes when this rekey's decision is written. Absent, it reads zero and
 * says nothing.
 */
typedef struct kestrike_rekey_result {
	uint64_t decision;
	uint32_t result;
	uint32_t cause_present;
	uint32_t decision_present;
	uint8_t cause;
} kestrike_rekey_result;

/*
 * Moves the runtime's one principal to the KESTRIKE_KEY_LEN bytes at `key`,
 * at `key_epoch`, on the client of every endpoint or on none, and writes
 * how the rekey ended into `result`. The call blocks until the rekey is
 * answered or `deadline_us`, an instant on the runtime's clock, has come.
 * The library reads the key's bytes inside the call and keeps no pointer
 * to them, and it is a credential, never an object's key. A null `key` is
 * refused with KESTRIKE_REFUSED, as a token that names no handle and a
 * `result` that is null or off its alignment are, with nothing written and
 * no rekey asked.
 *
 * One turn of the polling thread claims the rekey, behind every request
 * submitted ahead of the call and ahead of every later one, and decides it
 * in that turn. A request is live there from its submit until it has
 * retired: one that waits for the engine's room, one the engine holds, an
 * invalidate that awaits its acknowledgement, and one whose engine request
 * has not retired behind its terminal. A loan, an unread completion and a
 * request submitted behind the call are none. The runtime drains nothing:
 * a caller stops submitting and takes, waits on or cancels each ticket
 * first. Every client is asked before one is changed, so a refusal changes
 * no key and no session at any endpoint. A commit ends every session, and
 * the runtime opens a session with each endpoint again under the new key,
 * which succeeds once that owner holds the key at that epoch: the owner
 * is rekeyed first, and until its READY a request that is offered while
 * no endpoint of its slot has a session ends
 * KESTRIKE_OUTCOME_OWNER_UNAVAILABLE, unsent; a put that waits in its
 * entry to its deadline ends KESTRIKE_OUTCOME_NOT_STARTED, and a cancel
 * ends its request as at any time. An error inside the commit
 * contains the runtime, and the caller reads KESTRIKE_REKEY_UNKNOWN.
 *
 * A call is answered in this order: a closed admission first,
 * KESTRIKE_CAUSE_CONTAINED ahead of KESTRIKE_CAUSE_STOPPED; then another
 * rekey's place, KESTRIKE_CAUSE_BUSY; then the deadline.
 */
int32_t kestrike_rekey(kestrike_handle_token handle, uint32_t key_epoch,
		       const uint8_t *key, uint64_t deadline_us,
		       kestrike_rekey_result *result);

#ifdef __cplusplus
}
#endif

#endif /* KESTRIKE_H */

//! The hosted client's runtime: one polling thread that owns the dataplane and the request driver, started once in a process and stopped with a report.
//!
//! Invariants owned by this module:
//!
//! - ONE OWNER THREAD: the polling thread builds, turns and drops every value that is not `Send`, inside the bring-up call that lends it the transport and the receive view: the release boards, the source slots, the driver with its engine clients, and the engine's leases, none of which leaves it. The starter and the handles share with it the completion table under its lock, the engine's last counters, each endpoint's row, the count of the finished turns, the port's last read, its recoveries and its link under the lock of the turn's report, and the note a call of the counters leaves; the starter alone shares the start's one word with it; and nothing else is shared.
//! - THE THREAD'S WRITE SIGNALS ARE BLOCKED: the polling thread blocks `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` on itself as the first act of its body, in [`spawn`], ahead of the rig it builds and of every stage, and nothing lifts the block: the thread is the library's own and lives until the stop. So a line it writes while the client holds its port, or has initialized its environment, ends or stops no thread of the process, whatever the process's dispositions are: the native log of the port driver's reset, which a recovery of the port in place writes to the error stream where it gets to the driver's re-initialization, a line a native library writes on this thread, and a park's notice. Past the process's file size limit or into a pipe whose reader has closed, such a write fails as a write; from the background of a terminal that has `TOSTOP` set, it goes to the terminal. A thread this one creates starts with its mask. A thread that cannot block the three builds no rig and calls no stage: its start is refused at [`Stage::Thread`], unspent.
//! - THE SHELL HOLDS NO REQUEST LOGIC: [`Polling::turn`] moves requests from the table to the driver and terminals back, and the driver decides every outcome. It is generic over the driver's transport, so the cases turn it over the simulated link.
//! - A TURN VISITS THE REQUESTS IT DRIVES: beside its record for each entry of the table, by which a cancel finds its start, the polling side lists the entries whose requests it drives, each once, in entry order. A start the driver took joins the list at its entry's place, and one the driver refused never does. The starts of one turn move fewer places of the list than the table has entries: a turn whose starts would move as many or more lists what it drives anew in one read of its records, so a burst of starts costs a turn's list no more than that read beside those moves and one search of the list for each start it lists. A turn's pass reads the records of the listed entries and of no other entry, so its work follows the requests outstanding and not the table's entries. The pass takes an entry off the list in place where it reports the entry's retirement, and the rest keep their order. So a turn's reports stand as a pass over every entry leaves them: across entries in entry order, whatever the order of the starts, and one entry's in the order admitted, ended, retired. The table takes a turn's reports in that order, so the entries those retirements free go free in entry order: the ones whose terminal was taken and returned, or discarded by a cancel. An entry whose completion is unread or held goes free when its caller returns it.
//! - ONE ANSWER A START, UNDER THE START'S KEY: the table hands each start out with its key, the entry, the entry's generation and the number of that dispatch, and the polling side reports the admission, the terminal and the retirement of that start under that key, each once, in that order, and each terminal over the buffer its start came with, which the driver moves and never copies. Pairing each report with its own start's key is the polling side's to keep, and the table cannot check it for every report. What the table refuses is an admission, a terminal or a retirement whose key names no start its entry holds or that its entry does not owe, a second terminal or retirement among them, and a terminal over another buffer than its start's, which it hands back. An admission or a retirement under the live key of another request that is with the polling side it takes as that request's. The turn adds the count of what the table refused to the shell's, which reads zero while this invariant holds; a count of zero does not show that each report bore its own start's key. A start the driver does not take goes back to the table under its key, to wait in its entry again; one the table then refuses is counted with the refused reports. A cancel reaches the driver only for the start whose key it carries.
//! - A REFUSED REPORT ENDS WITH ITS TURN: the polling side reports a start under the one key it holds for it, so it has no other key to report a refused report under and reports it no second time. The turn counts the report and drops it outside the table's lock, a terminal with the buffer it carries and a start the table would not take back whole. What that costs is bounded. At the most, the request the report answered for gets no answer of the driver's, so its ticket reads the table's own `Expired` at its deadline, or the stop's outcome or a containment's, and its entry stays occupied until a proven stop discharges it, since the table frees an entry only behind the terminal and the retirement it took. The runtime goes on serving every other entry. No call of a service brings a refusal about: the count reads zero while ONE ANSWER A START holds.
//! - NO LOCK ACROSS A TURN OR A STOP: a turn takes the table's lock for its first section, where the lock's word tells it of work in the table, and for its last, where it has a report to publish, and calls the driver between them; a turn that decides a rekey takes it once more between the two, for the decision's own section; the stop ends the requests behind the thread's join.
//! - A TURN'S COUNTERS STAND AHEAD OF ITS TERMINALS: a turn records the engine's counters as it left them and, where it could have changed one, each endpoint's row, in one report, before it publishes what the driver decided; a turn that could have changed no row keeps the rows the report holds, which are then its own. So a caller that holds a completion the driver decided reads counters and rows that hold its turn, and never those of a turn before it. A terminal the table wrote itself, in a turn's first section, at a take or a wait at the deadline, or at the stop or a containment, stands behind no such record.
//! - A REKEY IS DECIDED IN THE TURN THAT CLAIMS IT: a turn hands the rekey its drain claimed to the driver at the rekey's place among the turn's work, behind each start queued ahead of it and ahead of each later one, with the configuration's one principal and boot nonces from the start's fill. So the turn was handed each of the earlier requests ahead of the rekey, and starts the later ones behind the decision. That its driver holds each earlier request that has not ended rests on a premise, that the driver takes each start the table hands the turn: [`serve`] builds the driver's table with the completion table's count of entries under the table's own limits, so a start finds room there, and a start the driver refuses all the same goes back to its entry and is none of the driver's operations when the rekey is decided. The turn writes the decision behind its report and ahead of its publication, so a caller that reads its answer reads the counters and the rows of the turn that decided it. An error inside the driver's commit leaves the clients under two keys and is a defect: it unwinds the turn, which contains the runtime by A TURN'S UNWIND IS CAUGHT, and the rekey's caller reads `Unknown`.
//! - THE TRANSPORT IS ON LOAN: the body keeps the transport by a mutable borrow, [`OnLoan`], and the driver's transport is a shared borrow of that loan, so the port returns to the bring-up's ordered release whatever the driver's construction answers and whatever the driver holds when the runtime stops. The driver's closing call, or its drop behind a turn's unwind, gives that shared borrow back and no more, and the body hands the port back.
//! - THE STOP CLOSES THE DRIVER ONCE, AHEAD OF THE PORT'S STOP: behind the turn that finds admission closed, which is the loop's last, and ahead of its own return, the body closes the driver once, by [`Driver::close`] at the shell's clock. The engine's client ends each get it has not decided and hands that get's CANCEL to the transport, with each frame of an earlier give-up that it still holds due, the CANCEL that a turn queued for a get it ended and the CANCEL or PUT CANCEL of a request it gave up while its owner may still hold it, in one pass for each endpoint, which receives nothing, waits for no reply, offers no CANCEL twice and ends, for that endpoint alone, where the transport refuses a send; a CANCEL whose session ended or has no send sequence left is dropped unsent. Admission is closed by then, so no request is admitted behind the close. The port's hand-back and the release's stop of the port stand behind the body's return, so a send the transport refuses delays neither that stop's proof nor a release, and the report of the close's sends goes nowhere. A frame of the close that the port's burst set aside, as one its device may have taken, counts in the prefix that send returns, so the close's report reads it as sent. It has no service behind it: it is settled where the burst hands its port back, behind a proven stop of the port alone and where no recovery's watchdog expired, and stays charged to its pools otherwise. The close runs no turn, writes no terminal and changes none: the stop ends each request that has no terminal, as it does with no close. A turn's unwind is no path of the stop and reaches no close: the body returns there with its driver dropped as the turn left it, so no turn and no close of the engine runs over that driver and no frame leaves for it (A TURN'S UNWIND IS CAUGHT).
//! - NO FRAME OF THE CLOSE REACHES A CONTAINED PORT: a recovery of the port that asked the supervisor to contain, by its watchdog's expiry or by the port's own stop that is not proven, leaves the burst's link lost before the body reaches the close, and the burst refuses each send on a link that is not up before it builds a frame. That check is the one owner of the rule for the close, which runs behind a containment as on every path of the stop and counts each CANCEL as lost; a port whose due recovery a closed admission held back is refused the close's frames by the burst's own test of a recovery that is due, with its link up (NO RECOVERY BEHIND A CLOSED ADMISSION); no turn of the driver runs there, since a containment closes admission and the turn that finds it closed returns ahead of the driver's call. Under the parking supervisor the containment holds the polling thread for good, so the body never reaches the close. A port's own stop that is not proven asks the supervisor on the polling thread itself: the parking supervisor parks that thread, and the controller supervisor holds it until the controller's acknowledgement, behind which the body goes on to the close. A watchdog's expiry asks it on the watchdog's worker, which the supervisor parks or holds in the same way; the expiry interrupts no native step, so the polling thread stands in the recovery's step under way until that returns, and from there in the join of that worker.
//! - AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: the port's burst recovers in place inside its reclaim, which each poll of the driver asks for last. The loan records that a poll asked, and the body's loop makes the reclaim once a turn, whatever the count of polls that asked, behind the turn's publication and outside the table's lock, ahead of the thread's wait and so of the next turn's sends. Of a reclaim that comes in two halves, as the burst's does, each poll's ask makes the cleanup half at once: the burst services its device there, which reads a reset, and then makes the cleanup that returns what the device finished, so a buffer returns between the poll's sends and the turn's offers. The loop makes the recovery half. On the turn whose service reads a reset the burst makes no cleanup and refuses each send behind that reading, so the turn's offers send nothing into a port whose reset the service has read. So a request whose outcome a turn published reads it through its wait whatever time that turn's recovery then takes. The driver decides nothing more until the recovery returns, and no deadline waits for it: a request the turn did not decide is ended at its deadline by its caller's take or wait, inside the recovery too, or is decided by a turn behind it. The loop makes its last reclaim behind the last turn that called the driver and returned, since the turn that finds admission closed returns ahead of the driver's call; that reclaim runs the recovery for a frame the turn's send set aside, which settles it behind a proven stop of the port, and begins none where it reads admission closed (NO RECOVERY BEHIND A CLOSED ADMISSION). A turn that unwound has no reclaim behind it. A frame still set aside where the burst hands its port back, one its recovery did not settle, one whose recovery a closed admission held back, one the close's send set aside or one the send of a turn that unwound set aside, is settled there, behind a proven stop of the port alone and where no recovery's watchdog expired, and what else the device holds returns at the ordered release's proven stop of the port and stays charged to its pools where that stop is not proven.
//! - NO RECOVERY BEHIND A CLOSED ADMISSION: where the call that the loop makes behind a turn finds a recovery due, behind a reset that the turn's poll read or a frame set aside, it asks whether admission is closed, and where it reads it closed, by a stop or a containment inside that turn or since, it begins none. A stop that closes admission behind that read meets a recovery that has begun. The port then goes back as it stands, and nothing is sent into it: the driver's close stands between that turn and the hand-back, and the burst answers each frame of the close `RecoveryDue`, behind a reset that the poll read, whose reading the recovery half puts back, and behind a frame set aside alike, so no CANCEL of that close leaves and the owner ends each such get by its own deadline. The look behind that call can still read the port's counts, once, where the turn asked a read: one admin command of the device, which reaches no ring. The stop waits for no restart of the port, a frame set aside is settled where the burst hands its port back, behind a proven stop of the port alone, and a pending reset ends at the ordered release's stop of the port. A turn that owes no recovery asks nothing, and while admission is open the recovery follows the turn's publication, as the invariant above states. The word is one section of the table's lock, taken and given back ahead of the recovery's first step, so no recovery runs under that lock, and the loan it is asked through is the polling thread's own cell, on which no other thread waits.
//! - A SEND REPORTS WHAT THE DEVICE MAY HOLD: the port's burst sets aside the first frame of a post its device may have taken and counts it in the prefix its send returns, as taken from its caller. The loan, [`OnLoan`], hands the driver that count as it is, so the engine offers the frame no second time: an invalidate offered again goes out under a new request number, and the owner could apply one ticket's purge twice. An invalidate whose frame is set aside so is not offered again and, where still pending, expires when a turn, a take or a wait observes its deadline.
//! - THE PUBLIC START LENDS THE PORT: which transport the driver is lent is a member of the polling thread's rig, [`Wire`], visible in this crate alone. [`start`] builds the one rig whose wire is the port, and no field of [`Config`] and no public call selects another; the client program's rig over the process's native stages names the port too, since its served start speaks to an owner. The other wire, `Silent`, sends and receives nothing and is compiled for the cases alone: the cases over the scripted stages lend it, since their port has no device behind it.
//! - A START AWAITS NO SESSION: [`start`] returns once the bring-up lent the transport and the driver stands over it. A stage that refuses returns behind the thread's join, with the release's outcome.
//! - THE SLOT'S SHARD IS DECLARED: the body hands the driver the configuration's slot list, one slot that lists each of the configuration's clients once under the shard number the configuration declares, and takes no shard from a READY. The driver compares each activating READY of an endpoint with that number, the first included, so an endpoint whose READY names another shard is offered no request, and the slot's requests end `OwnerUnavailable` while no endpoint of the slot serves, until an activating READY of one of them names the declared shard. The shard route table holds the routes the driver's build asks for the one slot and its endpoints, by [`routes_needed`]: a place for the declared shard, which the driver's build holds as its last refusal, ahead of its first turn, and one spare place for each endpoint, none of which the driver's own clients take, since each hands the table the frames of the declared shard alone.
//! - A CLIENT FOR EACH ENDPOINT THE SLOT LISTS: the body builds the request driver over every client of the configuration, each with a release board, an equal share of the source slots and a boot nonce of its own, so a request of a started client goes to an endpoint that its slot lists, the owner or a standby that took the slot over at a higher tenure, and to no other.
//! - ADMISSION CLOSES WITH THE THREAD: [`Runtime::stop`] closes admission, which is what ends the thread's loop, and a polling thread that unwinds outside a turn closes it as its frames go, so no request is admitted that no turn will run. A request that unwind found pending still ends at its own deadline, through `take` or `wait`. Where that thread parks behind its caught unwind, for a function in reach, its frames stay: the containment it tells ahead of the park closes admission there, and each request that has no terminal ends `Contained`.
//! - A TURN'S UNWIND IS CAUGHT: the serving loop runs inside one catch, entered once behind the start's word, and each turn of the request driver marks its own unwind, so a turn that returns costs nothing for the catch. A turn that unwinds contains the runtime there, with no supervisor asked, and runs no further turn: every request that has no terminal ends `Contained`, every later call is refused `Contained`, and the notice is told. The body then returns with no closing call, so the driver is dropped as the turn left it and the bring-up's ordered release makes the port's stop: it releases a stage only behind that stop's proof, and behind an unproven one the port asks the supervisor and nothing is released. An unwind of the reclaim, the look or the wait between two turns is none of a turn's: the catch resumes it with its own payload.
//! - A CONTAINED START AND A CONTAINED STOP JOIN NOTHING: a containment is told through the shell, [`Shell::contain`], ahead of the call of the supervisor that may hold its thread for good: by the shell's supervisor where the port, the recovery's watchdog or the teardown watchdog asks, by the serving loop behind a turn's unwind, by the polling thread ahead of its own park for a network function in reach, and by a stop whose joined release shows no proven stop. The notice is the one word behind the start's own, so a start that waits returns [`StartError::Contained`], naming the stages it holds, a stop that waits returns its report with the outcome `Contained` and no release, and a stop of a runtime that was contained before returns at once. Neither joins the polling thread: its handle is let go, never dropped and joined by no call while the thread may be held, and letting it go allocates nothing. Dropping a [`Runtime`] follows the stop's steps, and on a report with `release: None` the dropping thread parks indefinitely with [`HELD_CONTAINED`] as its notice; the park holds that thread alone, and a return from `main` or an exit on another thread still ends the process.
//! - THE LOCK OUTLIVES AN UNWIND: the polling thread gives the lock of the mappings' directory back only behind a release that ran to its end and left no network function in reach. Behind a held release, and where the bring-up, a stage, a hook or the body unwinds, the port, the pools and the arena stay held, so the lock stays with the process for its life and no other process binds that directory or starts on it. The hook ahead of the arena's release is the exception among them: where it unwinds, every release stage but the arena's ran and the arena stays mapped, and the lock stays with the process as well. It stays the same way with a start that ended with its network function in reach, whose release may have run to its end: the device may still be live.
//! - THE BOOT IS MARKED AHEAD OF THE ARENA: a start that holds the lock of its mappings' directory reads the mark of the boot under that lock and lays its own there (`OwnerLock::admit_boot`, `OwnerLock::lay_boot_mark`), on its polling thread, behind the function's claim and directly ahead of the bring-up's call, whose arena stage is the start's first step that maps memory a device is given. The claim held the inventory to the running boot by the host's ID, read only where no mount covers it, so the inventory's boot ID is the running boot's: a standing mark is read against it, and the start's own mark holds it. Between the claim and the lay stands that read alone, which maps nothing. A mark of the running boot, and one that holds no boot's ID, refuses the start as the mappings' own, at the mark's name and at a name a removal set it aside to, and so do a listing of the directory that fails, an entry at either name that is no regular file, does not read or is not held by the directory's mount (it stands on another mount, the kernel gives no mount ID for it, or its mount does not read), and a lay that fails: no stage is called, nothing is mapped, and the lock and the reservation go back. The read and the lay are the polling thread's first acts on a file, and they stand behind the block of SIGXFSZ, SIGPIPE and SIGTTOU that is the first act of its body (THE THREAD'S WRITE SIGNALS ARE BLOCKED), so a write refused at the process's file size limit fails the lay and refuses the start, where the signal's default action would end the process. A mark that holds the well-formed ID of another boot is stale, and the admission removes it. The thread lifts its mark only where it gives the lock back, behind a release that ran to its end with no network function in reach, so a release that ran to its end does not lift it alone. A held release, a start in reach and an unwind of the thread each keep the mark as they keep the lock, and the end of the process keeps it too. A later start over the same mappings' directory in the same boot is then refused ahead of its arena, whichever process runs it, until the host is rebooted. A start that the bring-up refuses with nothing mapped, as for a thread whose core does not read, lifts the mark it laid. Each park of a hosted start stands inside the bring-up's call or behind its return or its unwind: the supervisor's, the polling thread's own, the starter's and that of a thread that drops the runtime. None can be reached between the claim and the lay, so each finds the mark laid and lays none. A lift that fails is told to the start's observer, and it can leave the mark at its name or at the name its removal took the entry aside to, where the boot's next start reads it, or nowhere; the public start watches nothing and returns its refusal or its report as it stands. The rule reads no DMA policy: it is one rule on every host. A rig with no lock, which only the cases over the scripted stages build, lays no mark.
//! - ONE START IN A PROCESS: a start takes the one reservation of the process's one environment on its calling thread, behind its configuration's checks and ahead of its table and its polling thread, and holds it through the bring-up, which takes none of its own. A second start whose configuration passes finds none and returns [`StartError::Started`] there, with nothing allocated or spawned and no native step taken; this module keeps no latch of its own.
//! - THE TABLE'S ENTRIES ARE CHARGED FIRST: the budget the bring-up's stages charge is the one the configuration's checks built and debited the completion table's entries to, their buffers, their records and their waiters in one debit, ahead of the table's allocation, the thread's spawn and every stage. A budget short of that debit is refused as the configuration's, with no stage called and no release to run, and so is a budget short of any charge behind it: the configuration's last check holds the whole of what the start charges against the stated limit, ahead of the reservation, so no stage refuses for a shortage of the budget that the sum counted.
//! - THE POLLING SIDE'S STORAGE IS CHARGED: the polling side's records of the requests it drives, its list of the entries that hold them and the two vectors a turn fills, its work and its reports, are debited to the same budget once, ahead of their allocation and first of what the runtime's body charges. A start whose budget does not hold them is refused at load, by the configuration's last check, naming `polling side`, and no turn allocates for them.
//! - A STOP ENDS EVERY REQUEST ONCE ITS OUTCOME IS KNOWN: [`Runtime::stop`] closes admission, waits for the polling thread's end behind the bring-up's ordered release or for a containment's notice, and ends each request that has no terminal `Stopped` only where that release shows the port's stop proven and its proof accepted by the registration, by a release that ran to its end or a held one that got behind the registration's undo; a put that still waits in its entry, which no turn started, ends `NotStarted` there. Behind those endings the same stop discharges, once, what the polling side owed the table for each request its driver took: the driver is closed with them and answers none, so no such entry stays counted in use once the stop has returned and its completion is taken and dropped. A release that shows no such stop contains the runtime, and so does a containment that comes first, during the release too: each request that has no terminal then ends `Contained`. A stop that proved nothing and returns, as one whose release is held, has its thread joined and its driver closed as well, and discharges nothing all the same: its containment ends the requests and leaves what the polling side owed, as its report errs to the safe side, so each such entry stays counted. An unproven stop of the port is the supervisor's: the port asks it to contain, the shell's supervisor tells the containment first, and the stop returns on that notice whatever the supervisor then does with the polling thread.
//! - THE FUNCTION IS STOPPED WHERE A START ENDS: the environment's probe turns the network function's bus mastering on and programs queues of the environment's own hugepage memory into it, and a port's stop turns that off. The polling thread claims the function ahead of the bring-up: the inventory is this host's, from this boot, the function stands on `vfio-pci` and shows an ENA's PCI id, and its `config` opens by the judged open. A refused claim refuses the start as the mappings', with no native step and nothing written. The function is asked once a start whose bring-up returns to show itself stopped, its bus mastering off and no request of its own pending, ahead of what the thread tells its starter and of the lock's return. A start that its registration or its port's attach refuses, or whose environment a refused page hold left live and not ready, is asked inside the bring-up's release, at the port's stop stage, ahead of the registration's undo, the environment's finish and the arena's release: under the claim that stage asks the stages' stop of the claimed function and, behind a stop that is shown, the function's reset through the port that holds it, read back, and where the stop or the reset is not shown, and so where no port of the start's environment holds the function, whatever its register reads, the release is held there, with the registration standing where one was made, the environment unfinished and the arena mapped. For every other end the thread asks its stages itself, where the bring-up's call returns at or behind this call's entry into the environment's native initialization with no stop of the port proven: a failed environment stage, whose arena's release stands ahead of the ask, a release held at the caller's stop, ahead of the port's stop stage, and a release held at a pool or at the undo behind an attached port. Where the start is shown to control the function, by a port of its own environment at the recorded address that reports the ENA driver's name and the recorded MAC, the stages clear the function's bus mastering, read the clear back and wait until the function shows no request pending, as the port's stop does. Where it is not, they write nothing and read the function's command register once, and the function counts as stopped only where that read shows bus mastering off and the function then shows no request pending. That read returns no start inside the release above: there a function with no port has no reset to show, and the release is held. It returns no start whose environment's stage failed at or behind the entry of that initialization's call and handed back no environment either, whatever the initialization's log shows of a probe: the thread has the read made, with nothing written, and holds that start as in reach whatever the read shows, since no port of the start holds the function and no reset of it can be read back. The thread asks nothing for a start that did not enter that initialization, which probed nothing, and for one that proved its port's stop. Where the function's bus mastering is not shown off, or a request of its own stays pending or cannot be read, or the reset that the release of a refused start asks is not shown, the device may still reach memory the process hands back at its exit, and the start gives no refusal, no release and no panic: the polling thread of a start nobody watches tells the containment and parks there for good, so [`start`] returns [`StartError::Contained`] and [`Runtime::stop`] its contained report, each with no join, and the drop of a runtime parks its thread on that report; a start of the client program arms its starter's half of the hold there, [`StarterHold`], and the starter parks where that half drops. A stage's refusal or a stop's release that returns speaks of its own call alone: the call did not enter native initialization, or the function's bus mastering read off with no request of its own pending, by a proven stop of the port, by the start's own clear read back, or by a read where the start wrote nothing; behind a refusal of the registration or of the port's attach, and behind an environment left live and not ready, by the start's own clear with the function's reset read back behind it, and by no read alone. `Ok` returns a running client. Neither the clear nor the read releases anything.
//!
//!   NOT KEPT at one end, the end that the decision of 2027-01-02 names, "A hosted start whose native initialization was entered and failed ends contained, whatever its network function reads": the hosted start claimed its function and entered native initialization; its probe ran or may have run, its environment stage returned no environment, no port showed control and no subsequent reset was read back. NOT KEPT here are safe leave on an earlier environment-stage refusal and the promised ordinary refusal when bus mastering reads off and Transactions Pending then reads clear. The changed linked start returns contained instead. Both promises remain owed; no obligation on a contained start is withdrawn. If this end cannot be ruled out, keep the process and its remaining memory alive until the host or the device is confirmed contained from outside. The return is not confirmation. The failed-client history comes from the code and a scripted card, not a run on a device.
//! - AN UNWIND TAKES THE ASKING A REFUSAL TAKES: the polling thread catches an unwind of the bring-up's call with its payload kept, asks as THE FUNCTION IS STOPPED WHERE A START ENDS states, at the same statement and through the same reading, and resumes the same payload only behind the asking: behind an answer that the function is stopped or was not probed, or behind the arming of its starter's half of the hold. Where the function is in reach and no starter pays the hold, it tells the containment and parks, as behind a refusal: the start or the stop that waits on it returns contained, with no join, and the payload stays with the parked thread. So a panic of the polling thread that [`start`] or [`Runtime::stop`] resumes says of the function what a refusal or a stop's release that returns says. An unwind shows no release, so no stop of a port is proven to the thread, and it asks its stages also where a started port's own drop stopped that port inside the unwind: a second clear of a bit that is clear, read back once more, with the stop's wait behind it. It asks them as well where the unwind came out of the release's own asking, which a start refused at its registration or its port's attach takes at the port's stop stage: that asking gave no answer. An unwind names no stage either. One behind which no acquisition stage of the bring-up completed ended ahead of the environment's stage and is asked nothing, as a refusal there; every other unwind counts as entered. That asks too much in one window: an unwind between the arena's stage and the environment's probed nothing and is asked all the same, which costs the stop's reads of the function with no write, since no port of the start holds the function there, and the containment and the park where they do not show it stopped. Such an unwind left the environment's stage, and the thread holds it whatever the asking shows: the comment at its reading of the stages' times says why and how far. A stop of the function that itself unwinds where the thread asks it is a stop not shown. It is caught where it is asked and its payload is dropped there, so that panic alone never leaves the polling thread: the panic hook reported it where it was raised, and the thread then tells the containment and parks, or arms the hold its starter parks on. Where a started port's drop cannot prove its stop, the port asks the supervisor inside the unwind, ahead of the catch: the shell's supervisor tells the containment first, and the parking supervisor then holds the thread there. A turn's unwind does not reach this catch: the serving loop catches it inside the bring-up's call (A TURN'S UNWIND IS CAUGHT), the body returns, and the thread asks as it does behind a stop. The catch holds in a build whose panics unwind. In a build whose panics abort, and for a panic that escapes a destructor inside an unwind, which aborts as well, the process ends where the panic is raised, with nothing asked, as [`Runtime`] states of a process that ends with no stop.
//! - THE THREAD'S SLEEP HAS A PERIOD OF ITS OWN: between two turns the thread waits no later than the driver's returned time, and never to that time alone: while it holds a request it turns again within [`OUTSTANDING_PERIOD_US`], and while it holds none within the configuration's `idle_sleep_us`, the period at which an idle runtime services its device. A submit, a cancel and the stop wake it at once. The periods bound what the thread asks of its timed wait; the system's scheduling is not this module's to promise.
//! - A TURN'S LENGTH ENDS AT ITS RETURN: each turn that makes a report is timed, from its own time, which its drain reads, to one reading of the same clock that the turn makes as its last act, behind its publication, its wakes and its count of refused reports. The length is folded there into the longest turn of the span that a snapshot opened ([`Handle::counters_opening`]), under the report's lock, with the mark that the last counted turn has returned. The reading stands ahead of that section, so a wait for the report's lock and the fold itself are in no turn's length. So a turn's length holds its pickup of a note, the driver's turn with the cleanup its polls make, and the publication; it holds no wait for the table's lock ahead of the turn's time, and nothing of what the loop does behind the turn: the port's owed reclaim, the look at the port and the thread's wait. A pass that finds admission closed returns ahead of the report and of the fold, so it is neither counted nor timed. The fold stands behind every other act of the turn, so nothing is added between the drain's reading of the clock and its second read of the word.
//! - THE NAMED CLOCK IS A LIVE THREAD'S: the polling thread names the id of its own CPU-time clock in the shell, behind the block of its write signals, and takes the name back as the last act of its body, behind a return and behind an unwind alike, each in a section of the lock under which [`Handle::poll_cpu_us`] reads that clock. So a read finds the name only while the thread that wrote it runs its body, and none is made through the id of an ended thread, which the kernel may give to a later one. No turn takes that lock and no turn reads that clock.
//! - ZERO IS THE PRODUCT'S IDLE SLEEP: the service writes `idle_sleep_us`, which has no default, and zero is the value the product runs at: the polling thread holds one core and never sleeps, the form in which the product's latency is measured. A value above zero costs three things. A request that finds the runtime idle waits for one wake of the sleeping thread ahead of its first turn, whatever the value, since a submit signals the thread. While the thread holds a request it asks its timed wait for no more than the smaller of [`OUTSTANDING_PERIOD_US`] and the value, so that sleep adds up to that much to the time a reply waits to be read, beside the kernel's timer slack; it limits the sleep and bounds no reply's latency, to which a turn's own work, the batches received ahead of the reply, a recovery of the port and the system's scheduling add. And the value itself is the longest sleep an idle runtime asks for between two services of its device.
//! - THE PORT IS READ ON A NOTE, AT MOST ONCE AN INTERVAL: no turn reads the port's counts for itself. A turn over a transport that has a port takes the note a call of the counters left at its pickup, behind its starts and ahead of the driver's turn, and a turn that took one reads the clock there: where no read was made yet, or [`PORT_READ_INTERVAL_US`] lie between the instant of the last read and that reading, the turn asks a read, and the same reading dates it; any other note is dropped, and no timer keeps it. A note left behind a turn's pickup, during the driver's turn among them, waits for the next turn that reaches its own pickup. A turn whose drain finds admission closed returns ahead of its pickup, so a close seen at a turn's drain prevents that turn's pickup, and a close that comes behind the drain does not: that turn still takes a note. A stop begins with that close, and behind a stop that has ended no turn runs to take one. The body's loop makes the loan's look at its port once a turn, directly behind the reclaim it makes behind the turn's publication, and a look that finds the port valid makes the read a turn asked, once, with neither the table's lock nor the report's held and with no answer of the turn waiting behind it. The read's six counts and its instant reach the handles in one write under the lock of the turn's report, ahead of the thread's wait, so a snapshot taken behind that look's write holds them; a caller that a completion of the same turn woke can take its snapshot ahead of that write. The request driver, its counters and the transport's trait take no part: the read is the loan's word, [`OnLoan`]'s, and its values are copied out through [`PortBoard`], which hands them to the shell.
//! - A RECOVERY ENDS THE PORT'S COUNTS: the first look that finds a recovery of the port begun, whether or not it left the link up, or the link other than up, writes all seven members of the port absent, in one write, over the numbers a read gave, and from then on no look reads the port, for the runtime's life. The look stands directly behind the recovery half, which runs a recovery, so it sees the recovery of its own turn, and no device call for a read is made while the link is not up. A snapshot taken behind that look's write reads the seven absent, and one a caller takes ahead of it, on a completion of the same turn, can still hold a read's numbers.
//! - THE LOOK THAT JUDGES THE PORT COUNTS ITS RECOVERIES: each look takes one copy of the transport's report, judges the port by its link and by that copy's count of recoveries begun, and hands the copy's two counts, the recoveries begun and the ones that left the link up, and the link itself as the transport gave it, to the shell in the look's one write: with the seven where the look reads the port or ends its counts, and by themselves where they alone changed. The first look writes them whether or not its turn asked a read of the port: the copy of the transport's report makes no device call and waits for no note. Where that turn did ask a read and the port stands valid, the same look reads the port and writes the seven with them. A look that writes no seven and finds the two and the link as the board last wrote them writes nothing and takes no lock. So the snapshot of the look that ends the seven counts the recovery that ended them and reads the link it left, the two rise while the seven are absent, and no snapshot counts a recovery that has not returned. The link reaches the snapshot by this write alone: the transport's own value, which no turn's report carries and no other member decides, and a transport with no port has no look, so its snapshot reads the link up.

use std::cell::{Cell, RefCell};
use std::convert::Infallible;
use std::fmt;
use std::mem::ManuallyDrop;
use std::num::NonZeroU32;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::task::Poll;
use std::thread::{self, JoinHandle};
use std::time::Instant;

use kept_threads::forget_payload;
use spdk_sys as sys;

use super::super::bringup::{
    self, CallerStage, Dataplane, Ended, Release, ReleaseReport, ReleaseStage, Returned, Stages,
    run,
};
#[cfg(test)]
use super::super::burst::BurstReport;
use super::super::burst::{Burst, Link, Port, PortCounts};
use super::super::dataplane::DataplaneError;
use super::super::ena::EnaPort;
use super::super::env::{Environment, Reservation};
use super::super::registration::{ArenaRegistration, DeviceStopped, Unregistered};
use super::super::watchdog::Supervisor;
use super::super::write_signals_blocked;
use super::HELD_CONTAINED;
use super::config::{Charged, Config, ConfigError, Valid};
use super::contained;
#[cfg(test)]
use super::handle::LeftBehind;
use super::handle::{Handle, PortRead, Recoveries, Shell};
use super::lock::{Ending, Report};
use super::trust::{client_record, elsewhere, owned, pinned, private, trust};
use super::worded::{Worded, short_of};
use crate::bind::{
    BootMarkRefusal, MAPPINGS_NAME, Mappings, MappingsError, OtherDirectory, OwnerLock,
};
use crate::net::driver::rekey_slot::{Decided, Rekey};
use crate::net::driver::table::{Started, Work};
use crate::net::driver::{
    self, Driver, DriverConfig, DriverError, DriverMemory, OperationId, PeerMemory, RekeyFailed,
    RekeyRefused, routes_needed,
};
#[cfg(test)]
use crate::net::{ClientRequests, FetchCore};
use crate::net::{
    DatagramError, Datagrams, EntropyError, KeyEntry, KeyError, Outgoing, PacketLease, PacketPool,
    Received, RekeyError, Releases, ShardRoutes, SourcesError, sources,
};
use crate::storage::device::connect::hold_once;
use crate::storage::{
    BufferArena, CpuSet, EngineBudget, EngineBudgetExceeded, LinuxPlatform, Platform, PoolKind,
    ValidatedBufferConfig, contain,
};

/// The longest the polling thread waits between two turns while it holds a request, in microseconds. No readiness signal tells the thread that the device holds a datagram, so a reply waits for the next turn: this period bounds that wait from the thread's side, beside the driver's own returned time, which is never later than the request's deadline.
pub const OUTSTANDING_PERIOD_US: u64 = 100;

/// The shortest time between the instants of two reads of the client port's counts, in microseconds, each instant the clock's reading where a turn took the note that asked its read: however often the counters are called, the polling thread reads the port at most once in this interval. One second is a working value; no field of the configuration sets it.
pub const PORT_READ_INTERVAL_US: u64 = 1_000_000;

/// A stage of a hosted start: the bring-up's own, and the three the runtime adds around them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The polling thread itself: the operating system refused it, or refused it the block of its three write signals, its core is unreadable, or it is allowed a CPU at or above the native environment's limit on a core's number and none below it. A dataplane value that the bring-up's own check refuses ahead of its first stage, zero payload descriptors or a batch of zero, reads as this stage too, with the process's one start unspent. A host posture that the start's DMA policy does not admit, which the bring-up refuses ahead of its arena, reads as this stage as well: that refusal names none of the bring-up's stages, as the unreadable core names none, and the stage's cause holds the bring-up's error.
    Thread,
    /// A stage of the dataplane's bring-up.
    Dataplane(bringup::Stage),
    /// The clients' memory over the lent arena and receive view: the polling side's own records and vectors, each client's release board and source slots, and the shard routes.
    Memory,
    /// The request driver with its engine clients, one for each endpoint the slot lists, each of whose constructions checks the receive view against the live transport: a control reserve that holds a client's batch and lies below the transport's effective receive ring plus that batch is refused here, and so is a client's upload retry interval of zero. The request driver's build holds the clients' fetch boxes together to the receive view's data capacity here as well, which refuses what a retirement took from boxes that passed the load. The slot list, each client's batch, a reserve below that batch, its session caps' ranges, its fetch boxes below the clamped fetch window, the clients' fetch boxes together above the receive pool's count less the reserve and the session policy's two values are refused ahead of every stage, by the configuration's checks.
    Driver,
}

/// Why a stage of a hosted start refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failure {
    /// The operating system refused the polling thread: its creation, with the kind of that refusal, or the block of `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` that is the first act of the thread's body, which reads `Other`.
    Spawn(std::io::ErrorKind),
    /// The bring-up's own error, which names its stage; an unreadable core and a DMA policy that admits no address mode on the host's posture name none and read as the thread's, and so do a value the bring-up's own check refuses and a thread that is allowed no CPU the native environment can name.
    Dataplane(bringup::StartError<Infallible>),
    /// The budget the body charges does not hold the polling side's own storage, the release board or the shard routes. A start does not read this for a short `dataplane.engine_bytes`: the configuration's checks hold the whole of what the start charges, these three among it, against that limit at load, and refuse a short one as [`StartError::Config`] with [`ConfigError::EngineBytes`], with the start unspent. The charge stays the stage's own behind that check, and a body run under another budget reads this variant.
    Budget(EngineBudgetExceeded),
    /// The arena's `ReadResponse` pool gives no source slots: its buffers are shorter than one fragment or are not free, or, with every buffer fit and free, the budget the body charges does not hold the slots' own records, which is [`SourcesError::Budget`]. That charge grows with the pool's count, up to the 65,536 slots a frame names, so a larger pool asks a larger `dataplane.engine_bytes`; a start whose limit is short of it is refused at load, as [`StartError::Config`] with [`ConfigError::EngineBytes`], since the checks' sum counts the slots' records, and a body run under another budget reads the stage's own refusal here.
    Sources(SourcesError),
    /// The request driver refused its build over the lent transport: its own refusal of the entries, the slots, the client's batch, the session policy's two values or fetch boxes that pass the receive view's data capacity, which a start refuses at load where they pass the receive pool's count less the reserve, as [`StartError::Config`] with [`ConfigError::Boxes`], so that only a view that retired a buffer or a body run over another view reads it here, a budget that does not hold the driver's table or the client's request table, which a start refuses at load for its `dataplane.engine_bytes`, as [`StartError::Config`] with [`ConfigError::EngineBytes`], so that only a body run under another budget reads it here, or the engine client's own refusal, as of a reserve below the live transport's receive ring plus the client's batch. The engine client's refusal of fetch boxes below one fetch window stands in its construction too, and no start reaches it: the configuration's checks refuse that value first.
    Driver(DriverError),
    /// The planted start gave up its wait for an owner's READY.
    #[cfg(test)]
    Awaited,
}

/// Why a start gave no runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartError {
    /// The configuration was refused ahead of any native step: by its own checks, by the rule of owner its mappings and their directories are held to, by the lock or the read of its mappings, because the mappings are no client's inventory, which record a storage controller or no network interface, or because they record another host's or another boot's devices; or by the mark of the boot in the mappings' directory, which the start read as the running boot's or as no boot's, at its name or where a removal set it aside, or could not read, list for, remove or lay. The start may be corrected and tried again in this process, except where a standing mark refused it: that refusal names the reboot that ends it. A running host whose own instance ID or boot ID cannot be read or stands under a mount is refused here as well, since no mappings can be held to this host and this boot then, and so is a start whose claim of the recorded network function is refused; [`ConfigError::Mappings`] lists the causes of a refused mappings path. The refusal itself spends nothing of the process's one native environment: a corrected value is started as a first start is, which a stage may still refuse, the polling thread's own among them, and reads `Started` behind an earlier start that spent or holds that environment.
    Config(ConfigError),
    /// An earlier start in the process spent or still holds the process's one native environment: a runtime that ran, a start that failed in or behind the environment's initialization, kept a mapping or unwound, a start that was contained, or a start under way. The call took no native step, and the value tells nothing of the start that holds the environment: where that start was contained, or its runtime runs, the process is to stay alive as that start or that runtime requires. The checks of the configuration's own value run first, so a second start whose value they refuse reads `Config`. The checks of the mappings' directory, lock, file and inventory run behind the start's reservation, so a second start reads `Started` ahead of them.
    Started,
    /// A stage refused. The polling thread is joined and the bring-up's release ran.
    Stage(Box<StageRefusal>),
    /// The start was contained: a stop of its port stayed unproven, a watched step of its release passed the teardown watchdog's deadline, or its network function stayed in reach, and the start's supervisor was asked to contain or the polling thread holds itself. The call joined nothing: the polling thread may be held for the life of the process, and the process is to stay alive until the host or the device is confirmed contained from outside.
    Contained {
        /// The bring-up's stages the start had completed when the containment was told, in the start's order. The process keeps what each of them acquired, less what the release gave back, ahead of the containment or behind it, which this value does not tell.
        held: Vec<bringup::Stage>,
    },
}

/// A stage of a start that refused, with what the start left behind it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageRefusal {
    pub stage: Stage,
    pub cause: Failure,
    /// The bring-up's release: its stages in order, or the stage it is held at.
    pub release: Release<Infallible>,
    /// The microseconds between the completions of the bring-up's stages, in the start's order: each stage's time runs from the completion of the stage before it to its own, so it is no time of that stage's call alone. The first, the arena's, runs from the start of the polling thread's bring-up and holds the bring-up's own steps ahead of the arena's stage, its check of the inventory among them.
    pub times: Vec<(bringup::Stage, u64)>,
}

/// The refusal as one line for a log: the stage, its cause, and how the release behind it ended, in one of two ways: it ran to its end, or it is held at a stage, and the process keeps the memory that release kept for its life while the call leaves it free to end. A cause that is the bring-up's own error prints in its `Debug` form, under a stage of the bring-up and under `Thread` for an unreadable core, a DMA policy that admits no address mode on the host's posture or a thread allowed no CPU the environment can name; every other cause is worded. The line leaves out the stages' times, the stages the release ran and the cause of a hold, which the refusal's fields hold.
///
/// An affected earlier library's `free to end` is not confirmation on this end. The module's note under THE FUNCTION IS STOPPED WHERE A START ENDS names this end and what is NOT KEPT there.
impl fmt::Display for StageRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the stage {:?} refused: ", self.stage)?;
        match &self.cause {
            Failure::Spawn(kind) => {
                write!(f, "the operating system refused the polling thread: {kind}")
            }
            Failure::Dataplane(error) => write!(f, "{error:?}"),
            Failure::Budget(exceeded) => short_of(f, "the clients' memory", exceeded),
            Failure::Sources(refused) => write!(f, "{}", Worded(refused)),
            Failure::Driver(refused) => write!(f, "{}", Worded(refused)),
            #[cfg(test)]
            Failure::Awaited => f.write_str("the planted start gave up its wait for a READY"),
        }?;
        f.write_str("; the ")?;
        ended(f, &self.release)
    }
}

impl std::error::Error for StageRefusal {}

/// The refusal as one line for a log. A refused configuration reads as [`ConfigError`]'s own line, which opens with the field its error names, and a refused stage as [`StageRefusal`]'s; the already-started line says which earlier starts leave a process so. A contained start's line names the bring-up's stages the start had completed and says what the kind's own text says: the call joined nothing, and the process is to stay alive until the host or the device is confirmed contained from outside. It is the one line of a start that tells a process to stay alive.
impl fmt::Display for StartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Config(refused) => fmt::Display::fmt(refused, f),
            Self::Started => f.write_str(
                "an earlier start in this process spent or still holds the process's one native environment: a runtime that ran, a start that failed in or behind the environment's initialization, kept a mapping or unwound, a start that was contained, or a start under way; this call took no native step",
            ),
            Self::Stage(refusal) => fmt::Display::fmt(refusal, f),
            Self::Contained { held } => write!(
                f,
                "the start was contained with the bring-up's stages {held:?} completed: the call joined nothing, the polling thread may be held for the life of the process, and the process is to stay alive until the host or the device is confirmed contained from outside"
            ),
        }
    }
}

impl std::error::Error for StartError {}

impl StartError {
    /// A refused stage with what its start left.
    pub(crate) fn stage(
        stage: Stage,
        cause: Failure,
        release: Release<Infallible>,
        times: Vec<(bringup::Stage, u64)>,
    ) -> Self {
        Self::Stage(Box::new(StageRefusal {
            stage,
            cause,
            release,
            times,
        }))
    }
}

/// What a stop left.
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use = "the report holds the stop's release, and what it left held"]
pub struct StopReport {
    /// The outcome the stop gave each request that had no terminal: `Stopped` behind the port's proven stop, where a put that still waited in its entry, which no turn had started, ends `NotStarted` instead; `Contained` where the release shows no proven stop whose proof the registration accepted, and where a containment came first, during the release too.
    pub outcome: driver::Outcome,
    /// The bring-up's release as the polling thread returned it: its stages in order where each completed, or the stage it is held at, with its cause and the stages that ran ahead of it. Nothing is held only where this reads a complete release: an arena whose release was blocked or whose unmap the kernel refused reads held at its stage behind a proven stop too. Absent where the stop returned on the notice of a containment: it joined no thread, the polling thread may be held inside or ahead of the release for the life of the process, and every stage the start completed, which [`Runtime::stages`] names ahead of the stop, counts as held, less what the release gave back, which the stop does not learn.
    pub release: Option<Release<Infallible>>,
}

/// The report as one line for a log. A report that holds a release reads by how that release ended, in the words a refused stage's line ends with. A report that holds none is a contained stop's: its line says that the stop returned on a containment's notice and joined no thread, and that the process is to stay alive.
impl fmt::Display for StopReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.release {
            Some(release) => {
                f.write_str("the stop's ")?;
                ended(f, release)
            }
            None => f.write_str(
                "the stop returned on a containment's notice and joined no thread: every stage the start completed counts as held, and the process and that memory are to stay alive until the host or the device is confirmed contained from outside",
            ),
        }
    }
}

/// One started hosted client: the one owner of its polling thread, not `Clone`. Dropping it takes the steps of [`stop`](Self::stop). Where those steps return on a containment's notice, with a report that holds no release, the thread that drops it parks for good behind one attempt at the client's contained notice. The drop holds that thread and no other: the process stays, with its memory and its locks, only while no other thread ends it by a return from `main` or an exit, which stays the service's to prevent. Behind every other report the drop discards the report and returns: a service that wants to read the report calls `stop`.
///
/// Where a stop, the drop's among them, leaves its release held, the process keeps the memory of the held stage and of every stage behind it for its life. The stop's report says whether the registration accepted the port's proof: `Stopped` in a release that ran to its end or one held behind the registration's undo, and `Contained` in every other. A release held at the undo itself reads as unproven whether or not the registration accepted the proof ahead of the hold, as where the teardown watchdog's thread cannot start or the unregistration refuses: the report errs to the safe side on purpose, and the requests then end `Contained`. Where the port's stop stays unproven, or a watched step passes its deadline, the runtime's supervisor is asked to contain: the runtime first ends every request that has no terminal `Contained` and wakes every caller, a waiting stop among them, and only then asks the supervisor, which may hold the asking thread for good. Behind a release that shows no proven stop and asked no supervisor, at a pool or at the undo among them, the polling thread clears the network function's bus mastering itself, reads the clear back and waits until the function shows no request pending before the stop returns its release, and where that is not shown it contains the runtime the same way and parks. So a stop that returns `Stopped` leaves the device stopped, whatever its release held: the held memory stays for the life of the process, and the process may end. A stop that returns `Contained` with no release leaves memory the device may still reach: the process and that memory are to stay alive until the host or the device is confirmed contained from outside, and neither the return of a call nor the drop of a handle is that confirmation. Dropping the runtime on such a report parks the dropping thread indefinitely.
///
/// # A process that ends with no stop
///
/// The stop runs where ordinary code reaches [`stop`](Self::stop) or drops the runtime, and nowhere else. A linked service ends with neither in four ways:
///
/// - a signal whose action ends the process: the process ends with no destructor run. `SIGTERM` under its default disposition is such a signal for a process that is not the first of its PID namespace. A default action that ignores or stops ends nothing, and the first process of a PID namespace takes no default action for a signal it has no handler for, `SIGTERM` among them, so its manager's stop reaches it only through a handler;
/// - [`std::process::exit`], which runs no destructor of a value that is alive, on the calling thread or on another;
/// - a runtime kept in a `static`, which nothing drops when the process ends;
/// - a panic in a build whose panics abort, which unwinds no frame.
///
/// In each the polling thread ends with the process inside the bring-up's call: the ordered release does not run, the port's stop is not proven, no request is given the stop's outcome and no report is read. The host is then left as a death by signal leaves it, which shows no return of its pages.
///
/// So a service is ended through a path on which its manager's stop reaches [`Runtime::stop`] in ordinary code: it takes the signal its manager sends in a handler or a waiting thread of its own, leaves its own loop, and calls `stop` from the frame that owns the runtime, ahead of its return from `main`. The runtime installs no signal handler of its own. A thread of the runtime that parks first sets `SIGINT`, `SIGHUP` and `SIGQUIT` to ignore for the whole process, so behind a park, of those three and `SIGTERM`, only `SIGTERM` still reaches a handler of the service.
pub struct Runtime {
    shell: Arc<Shell>,
    /// The polling thread, until the stop joins it or, behind a containment's notice, lets it go unjoined.
    thread: Option<JoinHandle<Release<Infallible>>>,
    times: Vec<(bringup::Stage, u64)>,
}

/// Lets go of the handle of a polling thread that a contained start or a contained stop left. The thread may be held for the life of the process, so its handle is never joined while the thread runs and never dropped. NOTHING IS ALLOCATED BEHIND THE NOTICE: the thread that a containment's notice wakes stands between that notice and its park, where a refused allocation would end the process the park is there to keep, so the handle goes into no list, which would grow there: it is forgotten, which allocates nothing and leaves the thread running as a kept handle does.
fn unjoined(thread: JoinHandle<Release<Infallible>>) {
    std::mem::forget(thread);
}

impl Runtime {
    /// A handle to the runtime's requests, for any thread.
    pub fn handle(&self) -> Handle {
        self.shell.handle()
    }

    /// The microseconds between the completions of the bring-up's stages, in the start's order, as [`StageRefusal::times`] states them: the first, the arena's, also holds the bring-up's own steps ahead of the arena's stage.
    pub fn stages(&self) -> &[(bringup::Stage, u64)] {
        &self.times
    }

    /// The reports the table refused over the polling thread's finished turns.
    #[cfg(test)]
    pub(crate) fn refused_reports(&self) -> u64 {
        self.shell.refused_reports()
    }

    /// The starts the polling thread's driver did not take and the table took back.
    #[cfg(test)]
    pub(crate) fn returned_starts(&self) -> u64 {
        self.shell.returned_starts()
    }

    /// The records the polling thread's passes read over its turns, as the shell counts them: the listed records each pass read and every record where a turn listed its requests anew. A start's or a cancel's lookup of its own entry is outside the count.
    #[cfg(test)]
    pub(crate) fn visited_records(&self) -> u64 {
        self.shell.visited_records()
    }

    /// The bytes the start's one budget held as used where the start returned: every charge of the start, from the table's entries to the driver's last.
    #[cfg(test)]
    pub(crate) fn charged(&self) -> usize {
        self.shell.charged_bytes()
    }

    /// Stops the runtime: closes admission, so every later `lend`, `get`, `invalidate`, `put` and `rekey` is refused `Stopped`; lets the polling thread close its driver once, which hands the transport the CANCEL of each get the engine had not decided and each frame of an earlier give-up it still held due, best effort and with no wait, and then leave the bring-up call, whose ordered release runs with the port handed back; joins the thread; and, where the port's stop was proven, ends each request that has no terminal `Stopped`, or `NotStarted` for a put that still waits in its entry, and discharges what the polling thread owed for each request its driver took, so that no such entry stays counted in use behind its completion. Completions stay readable through every handle, and a loan held across the stop stays valid, its put refused.
    ///
    /// The call returns behind the release, or on the notice of a containment, whichever comes first. A release that shows no proven stop of the port contains the runtime: each request that has no terminal ends `Contained`, every later call is refused `Contained`, and the report holds that outcome with the release. Where the port's stop stays unproven the port asks the supervisor to contain, and so does the teardown watchdog where a step of the release passed its deadline, which can stand behind a proven stop of the port, and the recovery's watchdog where a recovery of the port in place passed its own. The runtime tells the containment ahead of the supervisor's call, so this call returns on that notice with the outcome `Contained` and no release, and joins no thread: the supervisor may hold the polling thread, or the watchdog's thread that the polling thread waits on, for the life of the process. It returns the same way where the release shows no proven stop of the port and the clear of the network function's bus mastering that the polling thread then makes is not shown, or leaves a request of the function's own pending: that thread contains the runtime and parks for good. On a runtime that was contained before, by a containment while it served or by a turn that unwound, the call returns at once with that report.
    ///
    /// A report with no release says that no release is known to have run: the caller keeps the process alive until the host or the device is confirmed contained from outside. Between the notice and its return this call allocates nothing, so a refused allocation does not end the process there; what the service's own code does behind the return, on its way to keeping the process alive, stays the service's. The drop of a [`Runtime`] takes the same steps and, on such a report, parks the thread that drops it for good, since a drop has no caller to read the report.
    ///
    /// Nothing calls this for a service: a signal that ends the process, `std::process::exit`, a runtime in a `static` and a panic that aborts each end the process with no stop, as [`Runtime`] states, so a service's own code brings its manager's stop here.
    ///
    /// # Panics
    ///
    /// With the polling thread's own panic, where it unwound outside a turn of the request driver, whose unwind the thread catches. For a start over the native stages the panic shows this of the network function: the port was started, and the port's stop has cleared the function's bus mastering and read the clear back; a port that is still started as the thread's frames go runs that stop in its drop. Where the clear fails or does not read back, the function's Transactions Pending does not read clear behind it, because it stays set through the stop's wait or cannot be read, the driver's stop fails, or the function's reset behind that stop is not shown, the port asks the supervisor to contain, and this call returns its contained report in the panic's place. Where a recovery of the port unwound, its watchdog's deadline keeps running until the burst has dropped, behind the port's own stop, and an expiry there asks the supervisor on the watchdog's thread, so this call returns its contained report in the panic's place as well. A stop of the port can itself panic ahead of its request to contain. The pause in its reset of the function, behind the reset's write, is such a road: it is the standard library's sleep, which panics on a host whose system call policy refuses it. The pause in its wait for the function's pending request is none: it is `nanosleep`, called directly, and a refusal of it leaves the wait to its next read. On a thread that unwinds, the port's drop catches that panic and asks the supervisor in the stop's place, once, so this call returns its contained report there as well. The thread resumes a panic of its bring-up's call, which holds the runtime's body, only behind the asking a stop takes: this call panics so only where the network function was shown stopped or, for a start whose starter pays the hold, behind the arming of that hold; with no such starter, where it was not shown stopped the thread tells the containment and parks, and this call returns its contained report in the panic's place as well. In a build whose panics abort, the panic ends the process where it is raised, with nothing asked, as [`Runtime`] states.
    #[must_use = "the report tells whether the process may end: behind a report with no release the device is not shown stopped, and the process is to stay alive"]
    pub fn stop(mut self) -> StopReport {
        match self.end() {
            Some(Ok(report)) => report,
            Some(Err(panic)) => std::panic::resume_unwind(panic),
            // The thread stands until this call or the drop joins it, and this call consumes the runtime.
            None => unreachable!("a runtime is stopped once"),
        }
    }

    /// The stop's steps, once: `None` where the thread was joined or let go before.
    fn end(&mut self) -> Option<thread::Result<StopReport>> {
        let thread = self.thread.take()?;
        self.shell.lock.close();
        // A CONTAINED START AND A CONTAINED STOP JOIN NOTHING: the wait is for the polling thread's end or for a containment's notice, whichever comes first, and a notice told ahead of this call is found at once. Behind its start's word the polling thread tells nothing, so a word here is a containment's.
        if self.shell.tell.told().is_some() {
            unjoined(thread);
            return Some(Ok(StopReport {
                outcome: driver::Outcome::Contained,
                release: None,
            }));
        }
        Some(thread.join().map(|release| {
            // A STOP ENDS EVERY REQUEST ONCE ITS OUTCOME IS KNOWN: a release that shows the port's stop proven lets the stop end the requests, and any other contains the runtime. The outcome is the table's own: a stop of a contained table ends no request and reads `Contained`.
            if proven(&release) {
                self.shell.lock.stop();
                // The join and the driver's close make the discharge sound: the close runs no turn and writes no terminal, so no report comes for a request the driver took. What gates it is the stop's own rule: a stop that proved nothing contains the runtime and ends no debt, so a request there ends `Contained` and its entry stays counted. Behind the discharge each such entry leaves the count of entries in use with its completion.
                self.shell.lock.discharge();
            } else {
                self.shell.contain();
            }
            let outcome = match self.shell.lock.contained() {
                true => driver::Outcome::Contained,
                false => driver::Outcome::Stopped,
            };
            StopReport {
                outcome,
                release: Some(release),
            }
        }))
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // The drop takes the stop's steps; a panic of the polling thread stays with that thread, and its payload is forgotten and never dropped here, since a payload's destructor is that thread's own code and could panic or block inside this drop. A report with no release came on a containment's notice, with no join and no release known to have run, and a drop has no caller to keep the process alive on it: the thread that drops parks for good, with the client's one notice. Behind an explicit `stop` the thread is taken already, and the steps give nothing.
        match self.end() {
            Some(Ok(StopReport { release: None, .. })) => hold_once(HELD_CONTAINED),
            Some(outcome) => forget_payload(outcome),
            None => {}
        }
    }
}

/// Whether `release`, the release of a start whose port attached, shows the port's stop proven: the port's stop cleared the function's bus mastering and read the clear back, and the registration accepted that stop's proof. A release that ran to its end through the port's stop shows that. A held release shows it where its stages hold the port's stop and, behind it, the registration's undo, which refuses while a leased device has not proved its stop. The port's stop stage alone shows a proof given, which a pool or the registration may still refuse, and the undo alone shows nothing of a port. The release of a start whose port never attached is not read here: it runs the undo with no port to stop, and its port's stop stage is the claim's own stop of the function, which [`in_reach`] reads by the start's refusal. The stop's report and the reading of a start's network function, [`in_reach`], both ask this, so the reading has one copy.
fn proven<E>(release: &Release<E>) -> bool {
    let stopped = |stages: &[ReleaseStage]| stages.contains(&ReleaseStage::PortStop);
    match release {
        Ok(report) => stopped(&report.stages),
        Err(held) => stopped(&held.ran) && held.ran.contains(&ReleaseStage::Undo),
    }
}

/// Whether a start that ended leaves its network function in reach of memory the process hands back at its exit. The start's caller claimed that function ahead of the bring-up, as each caller of this does, so the port's stop stage of a release that attached no port is the claim's own stop with the function's reset behind it. `refused` is the bring-up's error where the start was refused, and `release` the bring-up's release as the start ended with it, `None` for a start whose bring-up unwound, which names no refusal and shows no release. `stop` shows the function stopped, its bus mastering off and no request of its own pending, where the start's end does not answer already, by the stages' own [`stop_function`](Stages::stop_function): a clear with its read-back where the start is shown to control the function, and one read of the command register, with no write, where it is not, and behind either the wait until the function shows no request pending. It runs at most once, and not at all where the release of a bring-up that returned asked it. A `stop` that unwinds is caught here, with its payload dropped, and is a stop not shown.
///
/// Every error of the bring-up is named, with no arm for the rest, so a new end of a start does not compile until it is classed here:
///
/// - A refusal that belongs to no stage or to the arena's stands ahead of the environment's stage, whose native initialization probes the function and turns its bus mastering on: nothing was probed, and nothing is asked.
/// - A refusal of the environment's stage came ahead of that initialization's call or not, by [`EnvError::probed`](super::super::env::EnvError::probed), which counts an initialization that does not say whether its probe ran. Behind that call the release of an environment that returned none made no stop, and `stop` is asked. A hosted start is not read here at that end: its polling thread holds it as in reach by [`failed_at_its_initialization`], whatever its stages' one read of the function shows, and it holds a refusal whose log shows no probe the same way.
/// - A refused registration, caller's attach or port's attach attached no port, and neither did an environment that a refused page hold left live and not ready. The release asked the claim's stop itself, and behind it the function's reset, at its port's stop stage, ahead of everything it gives back. [`ReleaseStage::PortStop`] among the stages that ran is that stop and that reset shown, wherever the release then held. A release held at that stage is one of the two not shown, a function that no port of the start holds among the resets not shown, and the answer is `true` with no second ask. A release held ahead of that stage, at the caller's stop, asked nothing, and `stop` is asked.
/// - Every later refusal, and a start that reached its body, stands behind an attached port: a proven stop of the port, by [`proven`], cleared the function's bus mastering and read the clear back, and `stop` is asked where none is proven.
/// - A start whose bring-up unwound shows no release, so no stop is proven to its caller, and `stop` is asked. Its caller asks this only for an unwind behind a completed acquisition stage: one behind which none completed ended ahead of the environment's stage and probed nothing.
///
/// The answer is `true` only where the function may have been probed and is not shown stopped, because the stop failed, in the release or here, or unwound here: a clear that is not shown, by a refused write or read, an all-zero read or a read-back that differs, a function no port of the start holds whose register reads bus mastering on or does not read, and, behind bus mastering shown off on either arm, a function whose Transactions Pending stays set through the stop's wait or cannot be read. Apart from a stop that failed, the answer is `true` for the release of a start refused with no port attached that is held at the port's stop over a function whose reset is not shown or that no port of the start is shown to hold, whatever its register reads.
///
/// THE FUNCTION IS STOPPED WHERE A START ENDS: the polling thread asks this once, where the bring-up's call returns or unwinds, for a refused start, a stop and an unwound start alike, so the reading has one copy. The one start it does not ask this for is the hosted start that [`failed_at_its_initialization`] holds.
///
/// NOT KEPT at this end, which the module's note under THE FUNCTION IS STOPPED WHERE A START ENDS names: safe leave on an earlier environment-stage refusal and the promised ordinary refusal when bus mastering reads off and Transactions Pending then reads clear.
pub(crate) fn in_reach<E>(
    refused: Option<&bringup::StartError<E>>,
    release: Option<&Release<E>>,
    stop: impl FnOnce() -> std::io::Result<()>,
) -> bool {
    use bringup::StartError as Refused;
    // A `stop` that unwinds is caught, with its payload dropped, and is a stop not shown.
    let unshown = || !matches!(contain(stop), Ok(Ok(())));
    // A start whose bring-up unwound names no refusal and shows no release: no stop is proven to its caller.
    let Some(release) = release else {
        return unshown();
    };
    let owed = match refused {
        Some(
            Refused::Inventory(_)
            | Refused::Role(_)
            | Refused::Value(_)
            | Refused::CallerClaim(_)
            | Refused::Second
            | Refused::Core
            | Refused::BootMark(_)
            | Refused::Unheld
            | Refused::Config(_)
            | Refused::Dma(_)
            | Refused::Arena(_)
            | Refused::Pin(_),
        ) => false,
        Some(Refused::Environment(refused)) if !refused.probed() => false,
        Some(
            Refused::Environment(_)
            | Refused::Registration(_)
            | Refused::CallerAttach(_)
            | Refused::PortAttach(_),
        ) => match release {
            Ok(report) => !report.stages.contains(&ReleaseStage::PortStop),
            Err(held) if held.stage == ReleaseStage::PortStop => return true,
            Err(held) => !held.ran.contains(&ReleaseStage::PortStop),
        },
        Some(
            Refused::Map(_)
            | Refused::Verify(_)
            | Refused::CallerCheck(_)
            | Refused::View(_)
            | Refused::HeaderPool(_)
            | Refused::PayloadPool(_)
            | Refused::ReceivePool(_)
            | Refused::PortStart(_)
            | Refused::Stations(_)
            | Refused::Wire(_)
            | Refused::Burst(_),
        )
        | None => !proven(release),
    };
    owed && unshown()
}

/// Whether a hosted start ended at the end this rule holds: its environment's stage refused at or behind the entry of its native initialization's call, by [`EnvError::entered`](super::super::env::EnvError::entered), and handed back no environment. No reading of its network function returns that start. That initialization's probe may have programmed the function, whatever its log shows: a log that lacks the line of a probe is a diagnosis and no proof that no probe ran. With no environment no port is shown to the start, so nothing of the start can clear the function or reset it and read that back, and the release reached no stage `PortStop`; that says nothing of what the native libraries hold, nor of a reset inside the probe. `refused` and `release` are what [`in_reach`] takes.
///
/// Two ends beside it are none of it. A refused page hold that left the environment live and not ready has a release that asked the claim's stop at [`ReleaseStage::PortStop`] and, behind a stop that is shown, the function's reset: the stage ran where both are shown and is held where one is not, also over a register that reads quiet, and [`in_reach`] reads that release. A refusal ahead of the initialization's call had no probe of that initialization program the function. A start that refused before entering native initialization keeps its existing return. This rule adds no network-custody hold to that refusal, and it changes no existing held release.
///
/// NO MEMORY THAT A DEVICE CAN STILL WRITE IS GIVEN BACK: a command register that reads bus mastering off with no request pending does not show that the device writes no more, and its reset, read back, does. At this end no reset can be read back. So the polling thread, this function's one caller, holds the start as in reach there, whatever its function reads. It has its stages make one read of the function there, with nothing written to it, and whatever that check answers, the start is held; the check is made also for a refusal that reads as not probed. The thread holds an unwind that leaves the environment's stage the same way, by the stages' times where its catch returns.
///
/// The rule is the hosted start's alone. A caller of [`in_reach`] that runs no hosted start keeps that function's answer, and [`in_reach`] is not asked at this end.
fn failed_at_its_initialization<E>(
    refused: Option<&bringup::StartError<E>>,
    release: Option<&Release<E>>,
) -> bool {
    let (Some(bringup::StartError::Environment(refused)), Some(release)) = (refused, release)
    else {
        return false;
    };
    let stopped = |stages: &[ReleaseStage]| stages.contains(&ReleaseStage::PortStop);
    let asked = match release {
        Ok(report) => stopped(&report.stages),
        Err(held) => held.stage == ReleaseStage::PortStop || stopped(&held.ran),
    };
    refused.entered() && !asked
}

/// The notice of a thread that parks for a start [`in_reach`] answered for: the one line it attempts, at most once, ahead of parking, the polling thread of a start nobody watches and the client program's starter alike. The park stands with no line. The line is the same where no clear was made, because the start was not shown to control the function, where a clear was made and is not shown, where bus mastering was shown off and a request of the function's own stayed pending or could not be read, and where the release of a start that its registration or its port's attach refused showed the function stopped and did not show its reset, a function that no port of the start holds among them. It is the same as well for a start whose environment's stage failed at or behind the entry of its native initialization's call and handed back no environment, which parks whatever its function's register read. In the line a stop of the port is proven as [`proven`] asks: the port's stop gave its proof and the release ran through the registration's undo.
pub(crate) const HELD_IN_REACH: &str = "the client's network function may still reach memory: no stop of its port is proven, and the function is not shown stopped, which takes its bus mastering off and no request of its own pending";

/// The polling thread's half of a hold its start's own caller pays: it arms the hold where the start ended with its network function in reach, by [`in_reach`].
pub(crate) struct Owed(Arc<AtomicBool>);

/// The starter's half of that hold. Where the polling thread armed it, the thread that drops this parks for good with [`HELD_IN_REACH`] as its notice, and so keeps the process, its memory and its locks.
///
/// THE HOLD OUTLIVES AN UNWIND: the hold is paid where this value drops, which a starter's straight line and an unwind of it both reach. A starter declares it ahead of its runtime's start, so it drops behind the runtime. Where the runtime's drop joins the polling thread, the arming stands ahead of that drop's return. A drop on a containment's notice joins nothing and parks its thread there with the contained notice. A stop that returns on such a notice leaves that containment's hold to the starter. The drop is a load of the flag and the hold, and nothing in it can panic.
pub(crate) struct StarterHold(Arc<AtomicBool>);

/// The two halves of one hold: the polling thread's, which a starter gives its start's [`Rig`], and the starter's own.
pub(crate) fn starter_hold() -> (Owed, StarterHold) {
    let armed = Arc::new(AtomicBool::new(false));
    (Owed(Arc::clone(&armed)), StarterHold(armed))
}

impl Owed {
    fn arm(&self) {
        crate::net::serving::ignore_terminal_signals();
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Drop for StarterHold {
    fn drop(&mut self) {
        if self.0.load(Ordering::SeqCst) {
            hold_once(HELD_IN_REACH);
        }
    }
}

/// Writes how `release` ended, the words a refused stage's line and the line of a stop's report that holds a release both end with, behind the caller's `the ` or `the stop's `: the release ran to its end; or it is held at a stage, and the process keeps the memory that release kept for its life while the call leaves it free to end. The second holds by THE FUNCTION IS STOPPED WHERE A START ENDS: a refused stage or a report with a release speaks of a call that did not enter native initialization or whose function's bus mastering read off with no request of its own pending. A start or a stop that cannot show that returns no release, by A CONTAINED START AND A CONTAINED STOP JOIN NOTHING: the start reads [`StartError::Contained`] and the stop's report holds none, and their two lines, which are none of this text, tell the process to stay alive. A starter that pays the hold itself, by its half of [`starter_hold`], gets the refusal or the report back also where the function stays in reach: it parks where that half drops, and it prints no line of this text.
///
/// An affected earlier library's `free to end` is not confirmation on this end. The module's note under THE FUNCTION IS STOPPED WHERE A START ENDS names this end and what is NOT KEPT there.
fn ended(f: &mut fmt::Formatter<'_>, release: &Release<Infallible>) -> fmt::Result {
    match release {
        Ok(_) => f.write_str("release ran to its end"),
        Err(held) => write!(
            f,
            "release is held at {:?}: the process keeps the memory that release kept for its life, and this call leaves it free to end",
            held.stage
        ),
    }
}

/// What the polling thread tells its starter, once: the bring-up stages' times where the driver stands over the lent transport, or why the start gave no runtime.
pub(crate) type Told = Result<Vec<(bringup::Stage, u64)>, StartError>;

/// The polling thread's own frame over its shell, which closes admission where the thread unwinds. No turn runs behind an unwind, so a request admitted then would have no answer but its deadline's; closed, each later `lend`, `get`, `invalidate` and `put` is refused `Stopped`, as behind a stop. A thread that returns leaves admission as it stands: a stop or a containment closed it, which is what ended the thread's loop, and a refused start has no handle.
struct Unwound<'s>(&'s Shell);

impl Drop for Unwound<'_> {
    fn drop(&mut self) {
        if thread::panicking() {
            self.0.lock.close();
        }
    }
}

/// The polling thread's own frame over its shell, which names the thread's CPU-time clock there for the frame's life. THE NAMED CLOCK IS A LIVE THREAD'S: the frame stands behind the block of the thread's write signals and ahead of every other frame of the body, so it is the last to end, behind the body's return and behind an unwind alike, and it takes the name back in a section of the lock under which a handle reads the clock. A thread whose clock has no id names none, and a handle then reads no CPU time: Miri gives a thread no such clock.
struct Clocked<'s>(&'s Shell);

impl<'s> Clocked<'s> {
    /// The frame of the calling thread over `shell`, with the thread's clock named there.
    fn over(shell: &'s Shell) -> Self {
        let mut clock = 0;
        // SAFETY: `pthread_self` names the calling thread, which runs for the whole call, and `clock` is a local of this frame that the call writes one id through and keeps no pointer to.
        let named = !cfg!(miri)
            && unsafe { libc::pthread_getcpuclockid(libc::pthread_self(), &raw mut clock) } == 0;
        shell.clocked(named.then_some(clock));
        Self(shell)
    }
}

impl Drop for Clocked<'_> {
    fn drop(&mut self) {
        self.0.clocked(None);
    }
}

/// Spawns the polling thread over `polling`, which gets the shell and its end of the word to its starter and returns the release's outcome, and waits for what it tells. A thread that tells a refusal is joined here. A refusal told behind the bring-up stands behind the bring-up's release, and one told ahead of it, the thread's own or a rig's, has no release to run; a refused spawn has no thread to join. ADMISSION CLOSES WITH THE THREAD: a thread that unwinds closes admission as its frames go.
///
/// THE THREAD'S WRITE SIGNALS ARE BLOCKED: the thread's body first blocks `SIGXFSZ`, `SIGPIPE` and `SIGTTOU` on its thread, by the one call of [`write_signals_blocked`], and only then calls `polling`. Each of the three answers a write the thread can make with what it holds: `SIGXFSZ` a log written past the process's file size limit and `SIGPIPE` one written into a pipe whose reader has closed, each of which ends the process under its default action, and `SIGTTOU` one written from the background of a terminal that has `TOSTOP` set, which stops every thread with the port held. The block is the thread's and changes no disposition of the process, and it is never lifted, so a signal that a refused write left pending on the thread is not delivered. A thread whose block is refused does not call `polling`: it tells a refusal at the thread's stage, with the cause of a refused thread and a release that ran no stage, and drops `polling` with what it holds, so the start is unspent. That is the rule of the lines' helper and of a park, that a thread which cannot block the three writes nothing: what this thread writes is its stages' and the native libraries' to write, so it runs neither.
///
/// THE START'S WORD: the wait is the word's own, a condition under a lock, so the start's wait leaves nothing on its calling thread, whichever runtime started that thread. The thread's closure owns the word's ending, so a closure that ends with no word wakes the starter too. A thread that unwinds through the closure's body closes admission, in a frame of that body, ahead of that wake. A closure that its thread drops uncalled wakes the starter with admission as it stands, and the starter then unwinds and gives out no handle. A refused spawn drops the closure on the starter's thread ahead of the wait, and the start returns the thread's refusal.
///
/// A CONTAINED START AND A CONTAINED STOP JOIN NOTHING: the word is the shell's, and a containment tells its notice there from whichever thread contains, ahead of its supervisor's call. A start that reads the notice returns [`StartError::Contained`] and lets the thread's handle go unjoined, since the supervisor may hold that thread, or one it waits on, for the life of the process.
///
/// # Panics
///
/// With the polling thread's own panic, where it unwound ahead of telling.
pub(crate) fn spawn(
    shell: Arc<Shell>,
    polling: impl FnOnce(&Arc<Shell>, &Ending<Told>) -> Release<Infallible> + Send + 'static,
) -> Result<Runtime, StartError> {
    // The thread's own refusal: no stage ran, so its release holds none and no stage has a time.
    let refused = |kind| {
        let (cause, release) = (Failure::Spawn(kind), Ok(ReleaseReport::default()));
        StartError::stage(Stage::Thread, cause, release, Vec::new())
    };
    let blocked = write_signals_blocked;
    #[cfg(test)]
    let blocked = {
        let unblocked = super::UNBLOCKED.take();
        move || !unblocked && (cfg!(miri) || blocked())
    };
    let spawned = {
        let (shell, ending) = (Arc::clone(&shell), shell.tell.ending());
        thread::Builder::new()
            .name("kestrike-client".to_owned())
            .spawn(move || {
                // THE THREAD'S WRITE SIGNALS ARE BLOCKED: the body's first act, ahead of `polling`, which builds the rig and runs every stage. A thread that cannot block the three writes nothing, so it runs nothing: it tells the thread's refusal and drops `polling` uncalled.
                if !blocked() {
                    ending.send(Err(refused(std::io::ErrorKind::Other)));
                    return Ok(ReleaseReport::default());
                }
                // THE NAMED CLOCK IS A LIVE THREAD'S: the block of the write signals comes first, and a thread that cannot block them has returned above and names no clock. The clock is named here, behind the block and ahead of `polling` with its stages, in the frame that ends behind every other of the body's.
                let _clocked = Clocked::over(&shell);
                // `ending` stays the closure's own and is borrowed here, so it is dropped behind this body's frames, and with a closure that never runs.
                let _unwound = Unwound(&shell);
                polling(&shell, &ending)
            })
    };
    let thread = spawned.map_err(|error| refused(error.kind()))?;
    match shell.tell.told() {
        Some(Ok(times)) => Ok(Runtime {
            shell,
            thread: Some(thread),
            times,
        }),
        Some(Err(contained @ StartError::Contained { .. })) => {
            unjoined(thread);
            Err(contained)
        }
        Some(Err(error)) => {
            // The join waits for the thread's last frames. A refusal told behind the bring-up stands behind its release. A thread that unwound behind its told refusal leaves that panic's payload at this join, which is forgotten and never dropped: its destructor is the thread's own code, and the start returns the refusal it was told.
            forget_payload(thread.join());
            Err(error)
        }
        None => match thread.join() {
            Err(panic) => std::panic::resume_unwind(panic),
            // The thread tells before it returns, so a silent thread unwound.
            Ok(_) => unreachable!("the polling thread ended without telling its start"),
        },
    }
}

/// What a start's polling thread works with, built on that thread: the bring-up's stages, the arena's platform, the supervisor, the bound devices, the lock of their state directory where the start holds it, the transport the thread lends its driver, the start's observer, and the thread's half of the hold where the start's caller pays it.
pub(crate) struct Rig<S, P> {
    pub(crate) stages: S,
    pub(crate) platform: P,
    pub(crate) supervisor: Arc<dyn Supervisor>,
    pub(crate) mappings: Mappings,
    pub(crate) guard: Option<OwnerLock>,
    pub(crate) wire: Wire,
    pub(crate) observer: Box<dyn Observer>,
    /// The polling thread's half of the hold the start's own caller pays where the start ends with its network function in reach; `None` for a start with no such caller, whose polling thread then parks itself.
    pub(crate) hold: Option<Owed>,
    /// What a case runs on the polling thread between two turns, with the time the thread waits to.
    #[cfg(test)]
    pub(crate) between: Box<dyn FnMut(u64)>,
    /// What a case reads where the body ends: the port's own report, and what crossed the silent transport where the rig lent it.
    #[cfg(test)]
    pub(crate) crossed: Box<dyn FnMut(BurstReport, Option<Tally>)>,
}

/// The transport a start's polling thread lends its driver. The choice is the rig's alone: [`Config`] has no field for it, and every rig a build outside the cases holds names the port.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wire {
    /// The port's own transport, the burst the bring-up lends. The public start and the client program lend this one, always.
    Port,
    /// A transport no datagram crosses, [`Silent`], for the cases over the scripted stages, whose port has no device behind it.
    #[cfg(test)]
    Silent,
}

/// What a start's caller in this crate watches on the polling thread. The public start watches nothing.
pub(crate) trait Observer {
    /// Behind each acquisition stage of the bring-up that completed, in the start's order, behind the read of that stage's time and ahead of the clock read the next stage's time runs from.
    fn completed(&mut self, _stage: bringup::Stage) {}

    /// Where the release begins, with everything the start acquired still held; only a start that got behind the caller's attach is told.
    fn release_begins(&mut self) {}

    /// Between the bring-up's finish and the arena's release, with every release stage of the start run but the arena's and the teardown watchdog ended, or, where the environment's stage refused, behind no finish and no watchdog: `view` says whether the start made a receive view, which the finish dropped. Only a start whose release got that far is told: one refused at its arena's stage or ahead of it is not, and neither is one whose release held at the environment's finish or ahead of it.
    fn ahead_of_arena_release(&mut self, _view: bool) {}

    /// Behind the release, with the environment's native log where the stages kept it for their caller.
    fn released(&mut self, _native_log: Option<String>) {}

    /// Where the polling thread could not lift the start's mark of the boot behind a release that ran to its end with no network function in reach: `refused` says why, and the mark can stand still.
    fn unlifted(&mut self, _refused: &BootMarkRefusal) {}
}

/// The observer of a start nobody watches.
impl Observer for () {}

/// The rig of the public start over `stages`: the lock of the mappings' directory and the mappings read under it, no observer, and the port's own transport lent to the driver. The mappings' directory and every directory above it are held to the client program's rule of owner, [`trust`], ahead of the lock. Under the lock the file's entry as pinned is held to a local file system type, and the file to the rule of owner on the descriptor that is decoded. The inventory decoded is held to a client's, [`client_inventory`], ahead of the rig's return and so of every stage. The start holds its reservation of the process's one environment by then, so a second start is answered ahead of the lock, which its own earlier start may hold. [`start`] takes these steps over the process's native stages, and the cases take the same steps over the scripted ones.
///
/// # Errors
///
/// `Config`, naming `mappings`, where the rule of owner refuses the directory, a directory above it or the file, where the path reads an entry of a proc file system, where the directory or a directory above it stands on a file system of a type outside the local list (the types that `LOCAL` of `crates/kestrike/src/bind/local_fs.rs` names) or on one whose kind cannot be read, where the lock of the mappings' directory cannot be taken, where the directory's path leads to another directory once the lock is held, where the file's entry as pinned under the lock stands on a proc file system, on a file system of a type outside that list or on one whose kind cannot be read, or where the file cannot be read under it, as where its `eni.next_hops` names a next hop under an all-zero or a group MAC or two MACs for one hop address, its `eni.ipv4` names no one station, lies outside the subnet its `eni.cidr` records or is none of the addresses its `eni.addresses` saves, or its `eni.mac` is all zeros or a group address, or where the mappings are no client's inventory: they record a storage controller, as an owner's do, or no network interface. The lock is given back as this returns.
pub(crate) fn public<S, P>(
    config: &Config,
    stages: S,
    platform: P,
    supervisor: Arc<dyn Supervisor>,
) -> Result<Rig<S, P>, StartError>
where
    S: Stages<P>,
    P: Platform,
{
    let refused = |cause: String| StartError::Config(ConfigError::Mappings(cause));
    let directory = config.mappings.parent().unwrap_or(&config.mappings);
    // ONE RULE OF OWNER: the inventory names the devices and the peers' next hops, so its directory and every directory above it are held to the rule ahead of the lock, and under the lock the pinned entry to a local file system type and the file to the rule on the descriptor whose bytes are decoded.
    let trusted = trust().map_err(refused)?;
    let admitted = private(directory, trusted)
        .map_err(|cause| refused(format!("the mappings' directory: {cause}")))?;
    let entry = admitted.path.join(MAPPINGS_NAME);
    let guard = admitted
        .held
        .and_then(|held| OwnerLock::acquire_held(&held, directory));
    let guard = guard.map_err(|error| {
        refused(match OtherDirectory::of(&error) {
            Some(other) => format!("the mappings' directory: {}", elsewhere(directory, other)),
            None => format!("the lock of {directory:?}: {error}"),
        })
    })?;
    let pin = pinned(&guard, &entry).map_err(refused)?;
    let mut ruled = true;
    let admit = |entry: &std::fs::Metadata| {
        ruled = owned(entry, trusted);
        ruled
    };
    let mappings = pin
        .map_err(MappingsError::Io)
        .and_then(|pin| OwnerLock::mappings_of(&pin, admit));
    if !ruled {
        let rule =
            "is to be a regular file that root or this user owns and no other user can write";
        return Err(refused(format!("{:?} {rule}", config.mappings)));
    }
    let mappings = mappings.map_err(|error| {
        let path = &config.mappings;
        // A record of another format gets no word of the binder: its sentence says that no bind follows on this boot.
        refused(match error {
            MappingsError::OtherVersion { .. } => format!("{path:?}: {error}"),
            _ => format!("{path:?}: {error}; {BIND_WRITES}"),
        })
    })?;
    // A CLIENT'S INVENTORY: the role is held here, on the mappings this start decoded, ahead of the rig's return and so of every stage.
    client_record(&guard, &mappings)
        .map_err(|cause| refused(format!("{:?}: {cause}", config.mappings)))?;
    Ok(Rig {
        stages,
        platform,
        supervisor,
        mappings,
        guard: Some(guard),
        wire: Wire::Port,
        observer: Box::new(()),
        hold: None,
        #[cfg(test)]
        between: Box::new(|_| {}),
        #[cfg(test)]
        crossed: Box::new(|_, _| {}),
    })
}

/// Holds the calling thread, a start's polling thread, to a CPU the native environment can name as its core, ahead of the bring-up's read of that CPU. The environment refuses a core at or above `limit`, its bound on a core's number, and the scheduler puts a new thread on any CPU its affinity allows. So a thread that is allowed a CPU at or above `limit` is bound here to one CPU below it: the one it runs on where that lies below the limit, else the lowest it is allowed below the limit. A thread whose allowed CPUs all lie below the limit is left as it is, and so is one whose affinity cannot be read: the bring-up's own read then decides, and the environment's initialization binds the thread to the core it names.
///
/// # Errors
///
/// A refusal at the thread's stage, with an unreadable core's cause, where the thread is allowed a CPU at or above `limit` and none below it, or where the binding is refused.
pub(super) fn placed(limit: u32) -> Result<(), StartError> {
    let Ok(allowed) = CpuSet::current() else {
        return Ok(());
    };
    let below = |cpu: usize| u32::try_from(cpu).is_ok_and(|cpu| cpu < limit);
    if allowed.cpus().all(below) {
        return Ok(());
    }
    let bound = crate::soak::cpu_below(&allowed, limit)
        .and_then(|core| CpuSet::from_cpus(&[core as usize]))
        .is_some_and(|one| one.apply_current().is_ok());
    if bound {
        return Ok(());
    }
    let cause = Failure::Dataplane(bringup::StartError::Core);
    let release = Ok(ReleaseReport::default());
    Err(StartError::stage(Stage::Thread, cause, release, Vec::new()))
}

/// The process's native rig: [`public`] over the native stages, the running host's platform and the supervisor the configuration names, the parking one or the controller one over its channel, built on the polling thread once that thread is [`placed`] on a CPU the native environment can name. The stages are the client program's, [`native_stages`](super::native_stages), in the form that keeps the environment's native log: their environment stage echoes none of it, and the client program writes it with its last lines. The public start watches nothing, so the kept log ends with the stages and no line of it is written. The C boundary's start puts this rig under an observer of its own, which echoes the kept log of a start whose environment's stage did not complete.
pub(super) fn native(config: &Config) -> Result<Rig<bringup::Native, LinuxPlatform>, StartError> {
    placed(sys::RTE_MAX_LCORE)?;
    // The configuration's checks refused an endpoint id the controller supervisor does not take, so its construction refuses none here; one it refused all the same is the configuration's.
    let supervisor = (config.supervisor.supervisor())
        .map_err(|refused| StartError::Config(ConfigError::Supervisor(refused)))?;
    public(config, super::native_stages(), LinuxPlatform, supervisor)
}

/// Starts one hosted client from `config` and returns once its polling thread holds the dataplane and the driver stands over it. It awaits no session: a request submitted while no owner answers ends `OwnerUnavailable`. The driver opens a session at its first turn, and again by its session policy, whose two values are the configuration's `backoff_ceiling_us` and `silence_floor_us`.
///
/// The checks of `config` run first, on the calling thread. Their last holds the whole of what the start charges, the sum [`Config::engine_bytes_needed`] gives, against `dataplane.engine_bytes`: a budget short of it is refused as `Config`, naming that field with the limit, the bytes needed and the first part past the limit, ahead of the reservation, with nothing mapped and no stage run: the refused call takes no reservation and spends no start, so the corrected value may be tried again in the same process, where it starts unless another call has taken the process's one start, and then reads `Started`. The checks then debit the completion table's entries, their buffers, records and waiters, to the start's budget. The start then takes its reservation of the process's one environment, where a second start reads `Started`. The table is then allocated, the polling thread spawned, and the bring-up's stages run on that thread. The engine's client checks the receive view against the live transport inside its own construction, and refuses an upload retry interval of zero by that construction's first check, its rule on its two retry intervals; a fetch retry interval of zero does not reach that rule, since the checks of `config` refuse it. So those two refusals come from the polling thread as the start's `Driver` stage, behind the ordered release of what the start acquired; the client's batch, its session caps' ranges, its fetch boxes below the clamped fetch window, the clients' fetch boxes together above the receive pool's count less the reserve and the session policy's two values are refused ahead of them, by the checks of `config`; a zero descriptor count and a zero batch of the dataplane are refused on that thread ahead of the bring-up's first stage, as the start's `Thread` stage, with the start unspent.
///
/// A start that fails may be corrected and tried again in this process only where it ended ahead of the point at which the environment's initialization spends the process's one reservation: every `Config` refusal, a refused polling thread, a dataplane value the bring-up's own check refuses, a DMA policy that admits no address mode on the host's posture, and a refusal of the arena's stage, of the environment's own configuration or of a host posture the environment could not read, whose release ran to its end. Behind that point, as where the burst's stage refuses a recovery watch whose worker's thread did not start (`Burst(Watch)`), and behind a release that kept a mapping, a later start in the process reads [`StartError::Started`], so a retry needs a fresh process; the stage's name alone does not tell the two apart, since the environment's stage refuses on both sides of it. An environment stage that refused because the stream that keeps its native log did not open (`EnvError::Capture`) ended ahead of that point as well, and the process keeps that failed open: a later start in the process is refused at the same stage in the same way, so that retry needs a fresh process too. A start refused for a dataplane value laid its mark of the boot ahead of the bring-up's call and lifts it behind the refusal: where that lift fails and leaves the mark at its name, the corrected start is refused as `Config`, naming `mappings`, until the host is rebooted, as the text below states of the mark.
///
/// The process that calls this owns the runtime: from this call until the process exits it is not to be forked, and every other process a service needs is created before it. Where a refused start's release is held, the process keeps the memory of the held stage and of every stage behind it. Where a port's stop stays unproven, or a step of the release passed the teardown watchdog's deadline, the start's supervisor is asked to contain; the runtime tells the containment first, so this call returns [`StartError::Contained`], naming the stages the start holds, and joins no thread: the supervisor may hold the polling thread, or the watchdog's thread it waits on, for the life of the process. A start whose recorded network interface does not stand on `vfio-pci` or shows another device than an ENA by its PCI id, or whose function's `config` refuses its open, is refused as `Config`, naming `mappings`, ahead of any native step. So is a start in a boot that its mappings' directory is marked for: the directory's entry `cell-unstopped` holds the running boot's ID, or no boot's ID, because an earlier start there kept memory a device may still reach, and the refusal names the reboot that ends it. A start lays that mark ahead of its arena and lifts it behind a release that ran to its end with no network function in reach; a start that cannot lay it is refused the same way. A lift that fails is returned nowhere: the refusal or the stop's report reads as the release ran, and a mark the lift left at its name refuses the next start over that directory. A start that ends at or behind its environment's native initialization with no stop of a port proven returns its refusal only where its function is shown stopped: its bus mastering off, by a clear that read back, of a function the start is shown to control, or, where no port of the start's environment holds the function, by a read of the function's command register, with nothing written, and behind either no request of its own pending. Where that is not shown, the device may still reach memory the process hands back at its exit, and this call returns [`StartError::Contained`] as well: the polling thread tells the containment and parks for good with the lock of the mappings' directory. It returns [`StartError::Contained`] the same way for a start whose environment's stage failed at or behind the entry of that initialization's call and handed back no environment, whatever that initialization's log shows of a probe and whatever that read shows: no port of the start holds the function there, no reset of it can be read back, and a register that reads quiet does not show that the device writes no more. That start's mark of the boot stands with its lock, also behind a release that ran to its end. Behind a contained start the process is to stay alive until the host or the device is confirmed contained from outside. So a stage's refusal that returns says of this call that it did not enter native initialization or that its function's bus mastering read off with no request of its own pending, and a held release then binds the process to nothing but the memory it kept. `Ok` returns a running client, and `Started` says nothing of the start that holds the process's environment.
///
/// This end: the hosted start claimed its function and entered native initialization; its probe ran or may have run, its environment stage returned no environment, no port showed control and no subsequent reset was read back. NOT KEPT here are safe leave on an earlier environment-stage refusal and the promised ordinary refusal when bus mastering reads off and Transactions Pending then reads clear. The changed linked start returns contained instead. Both promises remain owed; no obligation on a contained start is withdrawn. If this end cannot be ruled out, keep the process and its remaining memory alive until the host or the device is confirmed contained from outside. The return is not confirmation. The failed-client history comes from the code and a scripted card, not a run on a device.
///
/// # A first program
///
/// A service's use of the runtime from its start to its stop, written from the crate's public paths as a service writes the body of its `main`: one configuration with every field written out, the start, one get with its wait, and the stop. The configuration passes every check of `config` and names a mappings' directory that cannot stand, below `/dev/null`, so the start is refused as `Config`, naming `mappings`, ahead of any native step: the answer a start gives where `kestrike-bind` has written no `mappings` file, as on a host whose network device it has not bound. The program prints that refusal and returns, so it runs as an ordinary user on a host with no bound device, and the lines behind the refusal are compiled and not run. The program takes every refusal that names `mappings` alike. A start is refused at `Thread` instead, behind the configuration's checks and ahead of the read of the mappings, where the operating system refuses its polling thread, or refuses it the block of its three write signals, or that thread cannot be held to a CPU below the native environment's limit on a core's number; the program prints the last of those refusals and returns as well. The arm that prints it takes the bring-up's two refusals that name none of its stages too, an unreadable core and a host posture that `dataplane.dma` does not admit; both stand behind the read of the mappings, so this program's start reaches neither. The program panics on every other refusal but a contained start, the operating system's refusal of the thread or of its block and a stage refused behind the thread's among them: a stage's refusal that returns lets the process end, as the text above says. Behind a start it keeps the get's answer, stops, and reads the stop's report before it prints anything. It holds its process in two places, each behind a containment: a start that returns `Contained` and a stop whose report holds no release each leave memory the device may still reach, so the program parks its thread for good at each, ahead of every print: `println!` panics on a write error. Every other answer the program reads lets its process end. The program catches no panic of `start` or of `stop`: one reaches it only behind a network function shown stopped or a start that did not enter native initialization, as `# Panics` states. The values are an example held to the configuration's checks alone; `docs/agents/hosted-client.md` states each field and the bounds a start judges behind its reservation.
///
/// ```
/// use std::net::Ipv4Addr;
/// use std::path::PathBuf;
/// use std::time::Duration;
///
/// use kestrike::native::DmaPolicy;
/// use kestrike::native::hosted::{
///     Config, ConfigError, Dataplane, Failure, KeyFunction, Outcome, PrincipalKey, Runtime, Slot,
///     Stage, StartError, StopReport, Supervision, Taken, start,
/// };
/// use kestrike::net::{Caps, ClientConfig, FetchConfig, UploadConfig};
/// use kestrike::storage::{HugepageSize, NodeMask, PoolKind, PoolSpec};
///
/// // One client for the one peer, under the runtime's principal.
/// let client = ClientConfig {
///     endpoint: 1,
///     principal: 7,
///     caps: Caps { slots: 64, window: 64 },
///     fetch: FetchConfig {
///         retry_us: FetchConfig::DEFAULT_RETRY_US,
///         attempts: FetchConfig::DEFAULT_ATTEMPTS,
///         window: 64,
///         // At least the fetch window as the engine clamps it, to 1 through 4,096, and, for the
///         // clients together, at most the receive pool's count less the reserve: the
///         // configuration's checks judge both. A get in flight holds one window of boxes, the
///         // lesser of the fetch window and the session's, and a planned owner advertises 32:
///         // toward it these 64 boxes carry two gets at once. A program that keeps `slots` gets
///         // in flight states 32 for both windows and 32 boxes for each slot.
///         boxes: 64,
///     },
///     upload: UploadConfig { retry_us: 10_000, attempts: 5 },
///     bootstrap_retry_us: 10_000,
///     // Above the engine's CONFIRM repeats.
///     bootstrap_attempts: 5,
///     // `batch` must be in `1..=64` and at most `dataplane.reserve`.
///     batch: 16,
/// };
/// let config = Config {
///     dataplane: Dataplane {
///         // Nine pages of 2 MiB. A hosted client puts, so the arena holds a `ReadResponse` buffer
///         // of at least one fragment.
///         pools: vec![
///             PoolSpec { kind: PoolKind::ReadResponse, count: 1, buffer_len: 16_384 },
///             PoolSpec { kind: PoolKind::PacketReceive, count: 1_024, buffer_len: 16_384 },
///             PoolSpec { kind: PoolKind::PacketHeader, count: 508, buffer_len: 4_096 },
///         ],
///         page: HugepageSize::TwoMiB,
///         nodes: NodeMask::from_nodes(&[0]).expect("node 0 is a node"),
///         // Validation requires the client's batch <= reserve < the receive pool's count.
///         // The driver stage requires the started port's receive ring + that batch <= reserve.
///         reserve: 600,
///         descriptors: 256,
///         batch: 8,
///         port: 9_000,
///         hugepage_dir: PathBuf::from("/dev/hugepages"),
///         dma: DmaPolicy { allow_no_iommu: false },
///         recovery: Duration::from_secs(30),
///         teardown: Duration::from_secs(60),
///         peers: vec![(Ipv4Addr::new(10, 0, 2, 7), 9_000)],
///         // At least the bytes this configuration's start charges, which the call below gives.
///         engine_bytes: 64 << 20,
///     },
///     // A service names the `mappings` file of the state directory `kestrike-bind` wrote for the
///     // host's network device.
///     mappings: PathBuf::from("/dev/null/kestrike/mappings"),
///     principal: 7,
///     // Example bytes and no credential of a deployment. A service takes its principal's 32 bytes
///     // from its deployment's secret, the key the owner holds for this principal, and the epoch
///     // the owner's keys load at.
///     key: PrincipalKey::from_bytes([0x5a; 32]),
///     key_epoch: 1,
///     clients: vec![client],
///     // One slot that holds endpoint 0 alone, the one client's index in `clients`. A service takes
///     // the shard number, from 1, from its deployment: the shard of the owner at the one peer.
///     slots: vec![Slot { shard: 1, endpoints: vec![0] }],
///     // The closed set's one member. Every client of a service is given the same one.
///     key_function: KeyFunction::KeyNumber,
///     // At least the client's request slots.
///     entries: 64,
///     metadata_cap: 1_024,
///     body_cap: 65_536,
///     idle_sleep_us: 0,
///     // At least the client's opening time: (bootstrap_attempts + 1) × bootstrap_retry_us.
///     backoff_ceiling_us: 1_000_000,
///     // At least the larger retry interval of the client's fetch and upload.
///     silence_floor_us: 1_000_000,
///     // The parking supervisor: asked to contain, it holds. A service with an external controller
///     // names `Supervision::Controller` with the controller's channel.
///     supervisor: Supervision::Parking,
/// };
///
/// // A service sizes its budget by the public sum, the bytes this configuration's start charges,
/// // and states a limit that holds it.
/// let needed = config.engine_bytes_needed().expect("the configuration's parts sum");
/// assert!(needed <= config.dataplane.engine_bytes);
///
/// # // A copy of the configuration with a budget of no byte: the last of the configuration's checks,
/// # // which holds the whole of the start's charges against the budget, refuses its start, so every
/// # // check ahead of that one took the example's
/// # // values, the check of the mappings path's form among them, and a refusal that names
/// # // `mappings` below is the start's own.
/// # let mut short = config.clone();
/// # short.dataplane.engine_bytes = 0;
/// # match start(short) {
/// #     Err(StartError::Config(ConfigError::EngineBytes { .. })) => {}
/// #     Err(refused) => panic!("{refused:?}"),
/// #     Ok(_) => panic!("a budget of no byte held the start's charges"),
/// # }
/// #
/// // This program catches no panic of `start`: the section "Panics" says what such a panic
/// // shows, a network function shown stopped or a start that did not enter native
/// // initialization.
/// let runtime: Runtime = match start(config) {
///     Ok(runtime) => runtime,
///     Err(StartError::Config(ConfigError::Mappings(cause))) => {
///         println!("the start refused its mappings: {cause}");
///         return;
///     }
///     Err(StartError::Stage(refusal))
///         if refusal.stage == Stage::Thread && matches!(refusal.cause, Failure::Dataplane(_)) =>
///     {
///         println!("the start was refused ahead of every stage of its bring-up: {:?}", refusal.cause);
///         return;
///     }
///     // A contained start holds the stages it names, and its device may still reach their memory:
///     // the process stays alive until the host or the device is confirmed contained from outside.
///     // On `StartError::Contained`, the caller must keep the process alive; `println!` panics on
///     // a write error.
///     Err(StartError::Contained { .. }) => loop {
///         std::thread::park();
///     },
///     // A stage refused behind the thread's carries the start's `release`. A refusal that returns
///     // shows that the start did not enter native initialization or that its network function's
///     // bus mastering read off with no request of its own pending, so the process may end; a
///     // held release keeps its memory with the process until the process exits.
///     Err(refused) => panic!("{refused}"),
/// };
///
/// let handle = runtime.handle();
/// let now = handle.now_us();
/// // One second on the runtime's clock.
/// let deadline = now.saturating_add(1_000_000);
/// // A get is refused where the table holds no free entry, where its deadline is not after the
/// // call's own read of the clock, and once admission is closed, by a stop or by the polling
/// // thread's unwind. A start awaits no session: where none is active when the driver offers
/// // this get, it ends `OwnerUnavailable`, and a service that reads that outcome submits a new
/// // get. The get's answer, its completion or its refusal, is kept and printed behind the stop:
/// // a completion stays valid across a stop.
/// let answer =
///     handle.get([0x11; 32], now, deadline).map(|submitted| handle.wait(submitted.ticket));
///
/// // Nothing of the program's own prints or panics between its start and this read of the stop's
/// // report; `stop` itself panics with the polling thread's panic, where that thread unwound, and
/// // then only behind a network function shown stopped.
/// // A stop that returns its release leaves the device stopped, whatever that release holds, so
/// // the process may end; a held `release` keeps its memory for the life of the process. A stop
/// // that returns no release returned on a containment's notice: the device is not shown
/// // stopped, and the process stays alive.
/// let report: StopReport = runtime.stop();
/// // Check `release` before printing because `println!` panics on a write error.
/// if report.release.is_none() {
///     loop {
///         std::thread::park();
///     }
/// }
/// match answer {
///     Ok(Taken::Done(completion)) => match completion.outcome() {
///         Outcome::Complete => println!("{} bytes", completion.bytes().len()),
///         other => println!("{other:?}, status {:?}", completion.status()),
///     },
///     Ok(Taken::Pending | Taken::Gone) => {
///         unreachable!("a wait answers a held ticket with its completion")
///     }
///     Err(refused) => println!("the get was refused: {:?}", refused.cause),
/// }
/// println!("{:?}, {:?}", report.outcome, report.release);
/// ```
///
/// This program is built against this library, where a refusal of the environment's stage no longer comes back at this end: the start returns contained, and the program's arm for a contained start keeps the process alive. NOT KEPT for this end: on an affected or unidentified library, handle an environment-stage refusal that cannot exclude this end like a contained start, before printing, panicking, handing it up to an exiting caller, or returning from `main`. Keep the process alive until containment is confirmed from outside.
///
/// # Errors
///
/// `Config` ahead of any native step; `Started` where an earlier start in the process spent or still holds the process's one native environment, a runtime that ran among them, also behind its stop; `Stage` for a stage that refused, behind the thread's join and the release; `Contained` for a start that was contained, with no join.
///
/// Each is an error a service hands up: [`StartError`] and a handle's [`Refused`](super::Refused) implement [`std::error::Error`], so a function that returns a boxed error takes a refused start and a refused call with `?`, and each prints as one line. A contained start is one a service does not hand up: its line says that the process is to stay alive, and the function below parks on it as the first program does, and on a stop whose report holds no release. `Started` tells nothing of the start that holds the process's environment, so a service ends its process on it only where no earlier start of that process was contained and no runtime of it runs.
///
/// ```no_run
/// use std::io::Write;
///
/// use kestrike::native::hosted::{Config, Handle, StartError, start};
///
/// type Handed = Result<(), Box<dyn std::error::Error>>;
///
/// fn serve(config: Config, key: [u8; 32]) -> Handed {
///     let runtime = match start(config) {
///         // A contained start is no error to hand up: its process stays alive, as the first program says.
///         Err(StartError::Contained { .. }) => loop {
///             std::thread::park();
///         },
///         // A refused configuration and a refused stage that return let the process end, so the `?` hands them up. It hands `Started` up as well, which tells nothing of the start that holds the process's environment: a service ends its process on it only where no earlier start was contained and no runtime runs.
///         started => started?,
///     };
///     let got = get(&runtime.handle(), key);
///     let report = runtime.stop();
///     match &report.release {
///         // A stop that returns no release was contained: the process stays alive.
///         None => loop {
///             std::thread::park();
///         },
///         // A stop that returns a release leaves the device stopped. A held one keeps its memory with the process, and the report's line says where it is held. The write's error is dropped: a refused error stream is no cause to fail behind this stop.
///         Some(Err(_)) => {
///             let _ = writeln!(std::io::stderr(), "{report}");
///         }
///         Some(Ok(_)) => {}
///     }
///     got
/// }
///
/// fn get(handle: &Handle, key: [u8; 32]) -> Handed {
///     let now_us = handle.now_us();
///     let submitted = handle.get(key, now_us, now_us + 1_000_000)?;
///     // A service reads the request's outcome from what `wait` returns; the example drops it.
///     let _ = handle.wait(submitted.ticket);
///     Ok(())
/// }
/// ```
///
/// This program is built against this library, where a refusal of the environment's stage no longer comes back at this end: the start returns contained, and the program's arm for a contained start keeps the process alive. NOT KEPT for this end: on an affected or unidentified library, handle an environment-stage refusal that cannot exclude this end like a contained start, before printing, panicking, handing it up to an exiting caller, or returning from `main`. Keep the process alive until containment is confirmed from outside.
///
/// # Panics
///
/// With the polling thread's own panic, where it unwound ahead of telling this call its answer. Behind an unwind of the bring-up's call, which holds the build of the driver, the thread takes the asking a refused stage takes, and it resumes its panic only behind the answer. So a panic of this call says of the network function what a stage's refusal that returns says: the call did not enter native initialization, or the function's bus mastering read off with no request of its own pending, by a proven stop of the port, by the start's own clear read back or by a read where the start wrote nothing. Where none shows it, this call returns [`StartError::Contained`], as for a refusal, and the panic stays with the parked thread. Behind a panic of the bring-up the lock of the mappings' directory stays with the process, with the mark of the boot the start laid, and what the unwind passed stays as a held release leaves it. In a build whose panics abort, a panic of the polling thread ends the process where it is raised, with nothing asked and no stop of a port, as [`Runtime`] states of a process that ends with no stop; a panic that escapes a destructor inside an unwind aborts the same way.
pub fn start(config: Config) -> Result<Runtime, StartError> {
    start_launched(start_reserved(config)?)
}

/// The first half of [`start`]: [`reserved`] under the reservation of the process's one environment.
pub(super) fn start_reserved(config: Config) -> Result<HeldStart, StartError> {
    reserved(config, Environment::reserve)
}

/// The second half of [`start`]: [`launched`] over the process's native rig, [`native`].
pub(super) fn start_launched(held: HeldStart) -> Result<Runtime, StartError> {
    launched(held, native)
}

/// [`start`] over the rig `rig` builds on the polling thread, under the reservation of the process's one environment that `reserve` gives: the start's two halves, [`reserved`] and then [`launched`] over what it holds.
///
/// # Panics
///
/// As [`start`]: with the polling thread's own panic where it unwound ahead of telling this call its answer, behind the asking an unwind of the bring-up takes.
pub(crate) fn start_over<S, P>(
    config: Config,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
    rig: impl FnOnce(&Config) -> Result<Rig<S, P>, StartError> + Send + 'static,
) -> Result<Runtime, StartError>
where
    S: Stages<P>,
    P: Platform,
{
    launched(reserved(config, reserve)?, rig)
}

/// A start between its two halves: the configuration that passed its checks, with the one debit of its table's entries, and the reservation of the process's one environment. No table, no shell and no polling thread stands yet, and no native step was taken. Between [`reserved`] and [`launched`] a caller may only prepare storage of its own. The value is made by [`reserved`] alone, is not `Clone` and has no default, so one validation and one reservation stand behind the one start [`launched`] builds from it. Dropped, it gives the reservation back by the reservation's own drop, and the process's start is unspent.
pub(super) struct HeldStart {
    valid: Valid,
    reservation: Reservation<'static>,
}

/// The first half of a start: the configuration's checks, then the reservation of the process's one environment that `reserve` gives.
///
/// ONE START IN A PROCESS: `reserve` is called once, on the calling thread, behind the configuration's checks and ahead of the table's allocation and the thread's spawn, so a second start reads `Started` with nothing built.
///
/// # Errors
///
/// `Config` for a configuration its checks refuse, with `reserve` not called; `Started` where `reserve` gives no reservation.
pub(super) fn reserved(
    config: Config,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
) -> Result<HeldStart, StartError> {
    // THE TABLE'S ENTRIES ARE CHARGED FIRST: the checks debited them to the budget the validated value carries, and its one consuming call builds the table from the same entries and caps and hands on what was charged.
    let valid = config.validate().map_err(StartError::Config)?;
    let reservation = reserve().ok_or(StartError::Started)?;
    Ok(HeldStart { valid, reservation })
}

/// The second half of a start: the table, the shell and the polling thread, over the rig `rig` builds on that thread, from what `held` holds. The reservation goes to the polling thread and on to the bring-up, which takes none of its own; it is given back where the thread is refused or `rig` refuses, since nothing is mapped by then.
///
/// # Errors
///
/// `Stage` for a stage that refused, the polling thread's own among them, and whatever `rig` refuses with.
pub(super) fn launched<S, P>(
    held: HeldStart,
    rig: impl FnOnce(&Config) -> Result<Rig<S, P>, StartError> + Send + 'static,
) -> Result<Runtime, StartError>
where
    S: Stages<P>,
    P: Platform,
{
    let HeldStart { valid, reservation } = held;
    let (table, charged) = valid.table();
    // NO ROW IS ALLOCATED BEHIND THE START: the rows of the endpoints are reserved here with the table, one row a client, ahead of the thread's spawn and of every stage.
    let shell = Shell::new(table, charged.config.clients.len());
    spawn(shell, move |shell, tell| {
        polling(&charged, reservation, shell, tell, rig)
    })
}

/// A starter reads the word that stands when it wakes: a word told behind one that nobody read replaces it. `unwatched` runs the polling thread with no starter, waits for that thread's end, and returns the word that stands then, the shell's final `Option<Told>`.
///
/// # Panics
///
/// `unwatched` propagates the polling thread's panic. It also panics if `reserved` rejects `config` or `reserve` returns `None`.
#[cfg(test)]
pub(crate) fn unwatched<S, P>(
    config: Config,
    reserve: impl FnOnce() -> Option<Reservation<'static>>,
    rig: impl FnOnce(&Config) -> Result<Rig<S, P>, StartError> + Send + 'static,
) -> Option<Told>
where
    S: Stages<P>,
    P: Platform,
{
    let held = reserved(config, reserve).expect("the case's start is held");
    let HeldStart { valid, reservation } = held;
    let (table, charged) = valid.table();
    let shell = Shell::new(table, charged.config.clients.len());
    let (polled, ending) = (Arc::clone(&shell), shell.tell.ending());
    let body = move || polling(&charged, reservation, &polled, &ending, rig);
    if let Err(panic) = thread::spawn(body).join() {
        std::panic::resume_unwind(panic);
    }
    shell.tell.told()
}

/// `given` behind a shell's wake, as a start hands its bring-up the supervisor it was given, for a case that asks a supervisor with no bring-up: a runtime over `table` for one endpoint, with `completed` noted as the stages its start completed, whose polling thread is a stand-in that tells no word and stays parked. Returns the runtime, the supervisor that contains its shell ahead of `given`, and the read of the shell's word, which waits for a word as a starter does. A stop of that runtime returns on a containment's notice alone, and so does its drop, which then parks its thread.
#[cfg(test)]
pub(crate) fn woken(
    table: driver::table::Table,
    completed: &[bringup::Stage],
    given: Arc<dyn Supervisor>,
) -> (
    Runtime,
    Arc<dyn Supervisor>,
    impl FnOnce() -> Option<Told> + use<>,
) {
    let shell = Shell::new(table, 1);
    completed.iter().for_each(|stage| shell.acquired(*stage));
    let supervisor = contained::over(&shell, given);
    let word = Arc::clone(&shell);
    let polling = thread::spawn(|| -> Release<Infallible> {
        loop {
            thread::park();
        }
    });
    let runtime = Runtime {
        shell,
        thread: Some(polling),
        times: Vec::new(),
    };
    (runtime, supervisor, move || word.tell.told())
}

/// The sentence that says which program writes a mappings file, behind each line of a file a start could take no current inventory from: one it could not read or decode, and one written on another instance. Each of those is a state of the file, and a bind into a directory that holds no record writes a current one. A record of a format this build does not read gets no such sentence: the build that wrote it releases it, and its own sentence says that no bind of this host follows on this boot.
const BIND_WRITES: &str =
    "`kestrike-bind` writes this file when it binds this host's network device";

/// The clause behind the line of a file whose record names another boot identity than the one the host reads now, in the start's refusal and in the client program's own line of it alike. The line names no program that writes the file: whether this host may release or bind is the runbook's to say, by its entry conditions, and the line clears neither.
pub(super) const CLEARS_NOTHING: &str = "this line clears no release and no bind: the Entry conditions of docs/runbooks/failover/RB-bind-volume.md say when this host takes them";

/// A refusal of an inventory, the claim's or the bring-up's, as the text behind the file's path. The check of the running host names one of three states. The file was written on another instance: it reads as the mappings' own sentence of it, with the sentence on the program that writes the file. The boot identity the record names differs from the one the host reads now: it reads as the mappings' own sentence of it, with [`CLEARS_NOTHING`] and no word of the binder. Or the running host's own instance ID or boot ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check, so no file can be held to this host and this boot: a state of the host, which a new bind does not correct, so that sentence stands alone. The claim names a fourth state, which a record of mappings format 5 adds: the record states the mark of the function it bound, the inode number of that function's directory under `/sys/bus/pci/devices`, and the function at the recorded address does not show that mark: it shows another, as where the interface was exchanged at that address inside the boot, or none that can be read. It reads as a sentence of its own, with the way on as `docs/client-host.md` states it, a reboot and a bind behind it, and no word that a bind writes the file: no bind follows on this boot. Any other refusal keeps the check's own form. The client program reads a start's refusal of another instance's or another boot's file by this text.
pub(super) fn unheld(error: &DataplaneError) -> String {
    match error {
        DataplaneError::Inventory("instance") => {
            format!("{}; {BIND_WRITES}", MappingsError::Instance)
        }
        DataplaneError::Inventory("boot") => format!("{}; {CLEARS_NOTHING}", MappingsError::Boot),
        DataplaneError::Inventory("host") => "the running host's own instance ID or boot ID cannot be read or stands under a mount, or the mount table cannot be read or fails its check, so the file cannot be held to this host and this boot".to_owned(),
        DataplaneError::Inventory("function") => "the record states the inode number of the bound function's directory under /sys/bus/pci/devices, and the function at the recorded address does not show it: it shows another, as where the interface was exchanged at that address inside the boot, or none that can be read; the way on is a reboot and a bind behind it, since this start bars every release and bind on this boot".to_owned(),
        other => format!("{other:?}"),
    }
}

/// The polling thread: builds the rig, runs the bring-up with the runtime's body under the start's `reservation`, tells the starter once, and returns the release's outcome. Behind a held release the lock of the mappings' directory stays with the process: the port may keep its device. It stays with the process as well where the bring-up, a stage, a hook or the body unwinds: the bring-up then runs no release stage and leaves the port, the pools and the arena held, and this thread's caller outlives the unwind. The hook ahead of the arena's release is the exception among them: an unwind out of it stands behind every release stage but the arena's, so the arena stays mapped, and the lock stays with the process as well. AN UNWIND TAKES THE ASKING A REFUSAL TAKES: an unwind of the bring-up's call is caught here, asked for as a refusal is, and resumed behind the answer, so this function unwinds with the bring-up's own payload only behind a function shown stopped, a start that probed nothing, or the arming of its starter's half of the hold; with no such starter it tells the containment and parks where the function is in reach.
fn polling<S, P>(
    charged: &Charged,
    reservation: Reservation<'static>,
    shell: &Arc<Shell>,
    tell: &Ending<Told>,
    rig: impl FnOnce(&Config) -> Result<Rig<S, P>, StartError>,
) -> Release<Infallible>
where
    S: Stages<P>,
    P: Platform,
{
    let mut rig = match rig(&charged.config) {
        Ok(rig) => rig,
        Err(error) => {
            tell.send(Err(error));
            return Ok(ReleaseReport::default());
        }
    };
    // THE FUNCTION IS CLAIMED AHEAD OF THE BRING-UP: a refused claim is the mappings' refusal, told ahead of every stage. The rig drops here with its lock, and the reservation with it, unspent.
    if let Err(error) = Stages::<P>::claim(&mut rig.stages, &rig.mappings) {
        let path = &charged.config.mappings;
        let refusal = format!("{path:?}: {}", unheld(&error));
        tell.send(Err(StartError::Config(ConfigError::Mappings(refusal))));
        return Ok(ReleaseReport::default());
    }
    // THE BOOT IS MARKED AHEAD OF THE ARENA: the claim held the inventory to the running boot, so the inventory's boot ID is the one a standing mark is read against and the start's own mark holds. The thread blocked its write signals as the first act of its body (THE THREAD'S WRITE SIGNALS ARE BLOCKED), so the lay's write at the process's file size limit fails as a step of the lay. A mark the admission refuses and a lay that fails are the mappings' refusal, told ahead of every stage. The rig drops here with its lock, and the reservation with it, unspent.
    let boot = rig.mappings.boot.as_str();
    let marked = |lock: &OwnerLock| {
        lock.admit_boot(Some(boot))?;
        lock.lay_boot_mark(boot)
    };
    let custody = rig.guard.as_ref();
    #[cfg(test)]
    let custody = custody.filter(|_| !planted(Plant::Unmarked));
    let laid = match custody.map(marked).transpose() {
        Ok(laid) => laid,
        Err(refused) => {
            let refusal = format!("{:?}: {refused}", charged.config.mappings);
            tell.send(Err(StartError::Config(ConfigError::Mappings(refusal))));
            return Ok(ReleaseReport::default());
        }
    };
    // THE LOCK OUTLIVES AN UNWIND: the lock of the mappings' directory leaves the frames an unwind drops here, ahead of the bring-up, and is given back below only behind a release that ran to its end.
    let guard = ManuallyDrop::new(rig.guard.take());
    // The room of a refusal's box is taken here, ahead of the stages: a start that ends with its function in reach tells its refusal behind the arming of its starter's hold, where a refused allocation would end the process.
    let room = Box::<StageRefusal>::new_uninit();
    let mut timed = Timed {
        shell,
        clock: Instant::now(),
        times: Vec::new(),
        observer: rig.observer,
    };
    // WAKE FIRST, THEN HOLD: the bring-up, its port and its watchdogs ask the shell's supervisor, which tells the containment ahead of the rig's own.
    let supervisor = contained::over(shell, rig.supervisor);
    // The one budget of the one build of the runtime's life: it holds the table's entries, and the stages, the client's memory and the driver charge it behind them.
    let mut budget = charged.budget;
    #[cfg(test)]
    let (mut between, mut crossed) = (rig.between, rig.crossed);
    #[cfg(not(test))]
    let between = |_: u64| {};
    let wire = rig.wire;
    // AN UNWIND TAKES THE ASKING A REFUSAL TAKES: an unwind of the bring-up's call is caught with its payload kept, and the same payload resumes below, behind the asking. The assertion of unwind safety covers what this frame reads, behind an unwind, of what the call could write. The native stages' answer reads the two members of their custody: its claim of the function's command register, written once, ahead of this call, and its word on whether a port of the start's environment holds the function, a flag written whole behind each reading of that port that shows a port or none, which decides it, left as it stood by a reading that failed, and cleared behind a close that consumed the port and behind a finish of the environment that returned `Ok`. So an unwind behind that finish finds the flag clear, and the thread reads the function and writes nothing to it: the finished environment holds it no longer. A flag an unwind left stale chooses between the clear and the read, and neither shows a function stopped that is not: the proof is the function's own readings, the read-back of the clear or the one read and the stop's wait behind either, which no half-built stage can give. The stages' times are pushed whole, one behind each completed stage, and are read for emptiness alone. The shell, which a containment behind the catch contains and tells through, stands under its own locks, each taken as it stands. The starter's half of the hold is not the call's to write.
    let ended = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        run(
            &mut rig.stages,
            &charged.config.dataplane.config(),
            &rig.mappings,
            None,
            Some(reservation),
            supervisor,
            None,
            rig.platform,
            &mut budget,
            &mut timed,
            |dataplane, timed| {
                let Dataplane {
                    transport,
                    view,
                    arena,
                    budget,
                    ..
                } = dataplane;
                // A release board for each client of this one driver, made here, so none carries a lease of an earlier client, and each stands in this frame, which outlives the driver that borrows it. Each numbers the request slots of every client's table and debits the start's one budget, in endpoint order.
                let slots = charged.config.request_slots();
                let boards = (charged.config.clients.iter()).map(|_| Releases::new(slots, budget));
                let releases: Result<Vec<Releases>, _> = boards.collect();
                // THE TRANSPORT IS ON LOAN: it stays this frame's, and its port goes back to the release whatever the driver's construction answers.
                let mut burst = transport;
                let served = match &releases {
                    Ok(releases) => {
                        let lent = || tell.send(Ok(timed.times.clone()));
                        let parts = Parts {
                            view,
                            releases,
                            arena,
                        };
                        let between = |until_us| between(until_us);
                        let nonce = crate::entropy::os_entropy;
                        let served = match wire {
                            Wire::Port => {
                                let served = serve(
                                    charged,
                                    shell,
                                    OnLoan::port(&mut burst),
                                    parts,
                                    budget,
                                    nonce,
                                    lent,
                                    between,
                                );
                                #[cfg(test)]
                                crossed(burst.report(), None);
                                served
                            }
                            // The burst stands in this frame untouched: no datagram of this driver reaches the port, and none of the port's reaches the driver. The silent transport reports the port's receive ring.
                            #[cfg(test)]
                            Wire::Silent => {
                                let mut silent = Tallied::over(Silent::beside(&burst));
                                let served = serve(
                                    charged,
                                    shell,
                                    OnLoan::new(&mut silent),
                                    parts,
                                    budget,
                                    nonce,
                                    lent,
                                    between,
                                );
                                crossed(burst.report(), Some(silent.tally));
                                served
                            }
                        };
                        #[cfg(test)]
                        returned(shell, charged, view, &releases[0]);
                        served
                    }
                    Err(exceeded) => Err((Stage::Memory, Failure::Budget(*exceeded))),
                };
                (Returned::Port(burst.into_port()), served)
            },
        )
    }));
    // THE FUNCTION IS STOPPED WHERE A START ENDS: the one place where a start ends: refused or stopped, with the release run or held, or unwound, with no release shown; ahead of a refusal's telling, of the lock's return and of the resumption of an unwind. A start that its registration or its port's attach refused was asked inside its release, ahead of everything that release gives back, and, where its bring-up returned, is asked no second time here.
    let (refused, release) = match &ended {
        Ok(ended) => (ended.body.as_ref().err(), Some(&ended.release)),
        // An unwind names no refusal and shows no release: no stop of a port is proven to this frame.
        Err(_) => (None, None),
    };
    // An unwind names no stage either: it counts as entered unless no stage completed.
    let entered = ended.is_ok() || !timed.times.is_empty();
    // NO MEMORY THAT A DEVICE CAN STILL WRITE IS GIVEN BACK: a start whose environment's stage failed at or behind the entry of its native initialization's call, with no environment handed back, is held as in reach whatever its function reads. The stages' one read of the function is made all the same, with nothing written, and a stop that unwinds is caught with its payload dropped: neither answer returns the start. Every other end is read by `in_reach`, which asks the stages at most once.
    // An unwind that leaves the environment's stage is held as that stage's returned failure is. The stages' times stand outside the catch and end at the arena's where the arena's stage completed and the environment's did not, so such an unwind left the environment's stage or the release behind its refusal. It may have left the stage behind the entry of its native initialization, and it names no refusal and shows no release to read. An unwind in that stage ahead of the initialization's call is held the same way: the frame cannot tell the two apart.
    let left_environment =
        ended.is_err() && matches!(timed.times.last(), Some((bringup::Stage::Arena, _)));
    let unported = left_environment || failed_at_its_initialization(refused, release);
    let in_reach = entered
        && match unported {
            true => {
                let _ = contain(|| Stages::<P>::stop_function(&mut rig.stages));
                true
            }
            false => in_reach(refused, release, || {
                Stages::<P>::stop_function(&mut rig.stages)
            }),
        };
    if in_reach {
        // THE HOLD OUTLIVES AN UNWIND: owed from here on, directly behind the reading and ahead of every call of the observer's whose unwind this frame does not catch. A starter that pays the hold itself finds it armed wherever it drops its half behind a stop or a drop that joined this thread; one that returned on a containment's notice ahead of this arming pays that containment's hold instead. A start with no such starter is held here, for good, with the lock of the mappings' directory in this frame. WAKE FIRST, THEN HOLD: the thread tells the containment ahead of its park, so the start or the stop that waits on it returns contained, and no refusal, no release and no panic leaves the runtime.
        match &rig.hold {
            Some(owed) => owed.arm(),
            None => {
                // The kept native log of an initialization that failed goes to the start's observer ahead of the containment's notice: this start returns `Contained`, which names no stage, and the observer of a start through the C interface makes its attempt at the log's echo here. The observer is called nowhere else ahead of a park, and an unwind of it is caught here with its payload dropped, so the notice and the park follow whatever it does.
                if unported {
                    let log = Stages::<P>::native_log(&mut rig.stages);
                    let _ = contain(|| (timed.observer).released(log));
                }
                shell.contain();
                hold_once(HELD_IN_REACH)
            }
        }
    }
    // The function is shown stopped or was not probed, or the starter's half of the hold is armed: an unwind of the bring-up goes on to the starter with its own payload. The lock stays with the process, and the mark of the boot with it.
    let Ended { body, release } = ended.unwrap_or_else(|panic| std::panic::resume_unwind(panic));
    // The release ran, or holds: the stages' native log, where they kept one, goes to the start's observer ahead of what the thread tells.
    (timed.observer).released(Stages::<P>::native_log(&mut rig.stages));
    let failed = match body {
        Ok(Ok(())) => None,
        Ok(Err(failed)) => Some(failed),
        Err(bringup::StartError::Second) => {
            tell.send(Err(StartError::Started));
            None
        }
        // The inventory is the mappings' own content, judged ahead of every stage; the bring-up gave the start's reservation back behind it.
        Err(bringup::StartError::Inventory(error)) => {
            let path = &charged.config.mappings;
            let refusal = format!("{path:?}: {}", unheld(&error));
            tell.send(Err(StartError::Config(ConfigError::Mappings(refusal))));
            None
        }
        Err(error) => {
            let stage = error.stage().map_or(Stage::Thread, Stage::Dataplane);
            Some((stage, Failure::Dataplane(error)))
        }
    };
    let lifts = release.is_ok() && !in_reach;
    // A CONTAINED START AND A CONTAINED STOP JOIN NOTHING: a containment told inside this start's release stands as the start's one answer, also where its supervisor returned and the release went on to here, so the refusal is told only where no notice was. The refusal takes the release with it, into the room taken ahead of the stages, so the telling asks the host for no memory: the start that is told joins this thread and drops what the thread returns.
    let release = match failed {
        Some((stage, cause)) if !shell.lock.contained() => {
            let refusal = StageRefusal {
                stage,
                cause,
                release,
                times: timed.times,
            };
            tell.send(Err(StartError::Stage(Box::write(room, refusal))));
            Ok(ReleaseReport::default())
        }
        _ => release,
    };
    // THE LOCK OUTLIVES AN UNWIND: a start that ended with its network function in reach keeps the lock as a held release does, also behind a release that ran to its end. THE BOOT IS MARKED AHEAD OF THE ARENA: the mark is lifted where the lock goes back, and stands wherever the lock stays. A lift that fails can leave the mark at its name, which the boot's next start then reads.
    if lifts {
        let guard = ManuallyDrop::into_inner(guard);
        if let (Some(lock), Some(laid)) = (&guard, laid)
            && let Err(refused) = lock.lift_boot_mark(laid)
        {
            (timed.observer).unlifted(&refused);
        }
    }
    release
}

/// The runtime's own stage beside the port: it leases no device, reads its clock behind each acquisition stage, notes each completed stage in the shell, where a containment's notice reads what is held, and tells the start's observer of each stage, of the release's beginning and of the place ahead of the arena's release.
struct Timed<'s> {
    shell: &'s Shell,
    clock: Instant,
    times: Vec<(bringup::Stage, u64)>,
    observer: Box<dyn Observer>,
}

impl<P: Platform> CallerStage<P> for Timed<'_> {
    type Error = Infallible;

    fn attach(&mut self, _: &mut ArenaRegistration<'_>) -> Result<(), Infallible> {
        Ok(())
    }

    fn check(&mut self, _: &ArenaRegistration<'_>, _: &BufferArena<P>) -> Result<(), Infallible> {
        Ok(())
    }

    fn stop(&mut self) -> Result<Option<DeviceStopped>, Infallible> {
        self.observer.release_begins();
        Ok(None)
    }

    fn detach(&mut self, _: &Unregistered<'_>) -> Result<(), Infallible> {
        Ok(())
    }

    fn completed(&mut self, stage: bringup::Stage) {
        let now = Instant::now();
        let took = u64::try_from((now - self.clock).as_micros()).unwrap_or(u64::MAX);
        self.times.push((stage, took));
        self.shell.acquired(stage);
        self.observer.completed(stage);
        // The next stage's time runs from behind what the observer did.
        self.clock = Instant::now();
    }

    fn ahead_of_arena_release(&mut self, view: bool) {
        self.observer.ahead_of_arena_release(view);
    }
}

/// A transport's reclaim in its two halves: the cleanup half, which returns what the device finished, and the recovery half, which takes its caller's word, asked where a recovery is due, on whether the recovery is held back.
type Halves<D> = (fn(&mut D), fn(&mut D, &dyn Fn() -> bool));

/// A transport on loan to the driver. The driver takes its transport by value and drops it where its build refuses, and the bring-up's release needs the port back whatever that build answers, so the polling thread lends the transport and keeps it: the body keeps the loan, and the driver's transport is a shared borrow of it, which reaches the transport for one call at a time.
///
/// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: the loan records a reclaim that a poll of the driver asks for, and the body makes it through [`reclaim_owed`](Self::reclaim_owed), behind the turn's publication. Where the transport's reclaim comes in two halves, the poll's ask makes the cleanup half at once, which returns what the device finished, and the body makes the recovery half, which can recover the port. NO RECOVERY BEHIND A CLOSED ADMISSION: the recovery half begins no recovery once admission reads closed.
///
/// A SEND REPORTS WHAT THE DEVICE MAY HOLD: the loan's send returns the transport's count as it is, and that count holds the frame the transport set aside as one its device may have taken. Such a frame is not the driver's to send again: the engine reads a frame no send took as one to offer again, and for an invalidate under a new request number, so the owner could apply one ticket's purge twice. An invalidate whose frame is counted so is not offered again and, where still pending, expires when a turn, a take or a wait observes its deadline.
pub(crate) struct OnLoan<'t, D> {
    /// The transport, borrowed for one call at a time: by the driver's calls, at its build and inside a turn, and by the body between two turns.
    transport: RefCell<&'t mut D>,
    /// Whether a poll asked for a reclaim that the body has not made.
    owed: Cell<bool>,
    /// The transport's reclaim in its two halves, where it has them: the cleanup half, which each poll's ask makes at once, and the recovery half, which the body makes behind the turn with its word on whether admission is closed. A transport with none has its whole reclaim made behind the turn.
    halves: Option<Halves<D>>,
    /// The loan's word, on the transport's port: it tells the board the port's link and which recoveries the transport's report counts, and reads the port's counts where the board asks. A transport with no port has no such word, and the runtime's body makes no board for it.
    port: Option<fn(&D, &PortBoard<'_>)>,
}

impl<'t, D> OnLoan<'t, D> {
    /// `transport` on loan, with its whole reclaim made behind the turn and no word on a port; `OnLoan::port` gives the port's burst its two halves and its word.
    pub(crate) fn new(transport: &'t mut D) -> Self {
        Self {
            transport: RefCell::new(transport),
            owed: Cell::new(false),
            halves: None,
            port: None,
        }
    }

    /// The loan's look at its transport's port, written on `board`: the word, called with the transport borrowed for that call alone. A loan with no word does nothing. The body calls it once a turn, directly behind [`reclaim_owed`](Self::reclaim_owed), where no call of the driver borrows the transport.
    fn look(&self, board: &PortBoard<'_>) {
        if let Some(port) = self.port {
            port(&self.transport.borrow(), board);
        }
    }

    /// This loan for a transport whose reclaim comes in two halves: `returns`, the cleanup half, which returns what the device finished, and `recovery`, the recovery half, which holds the recovery back where the word it is handed, asked where a recovery is due, answers that admission is closed.
    pub(crate) fn halved(
        self,
        returns: fn(&mut D),
        recovery: fn(&mut D, &dyn Fn() -> bool),
    ) -> Self {
        let halves = Some((returns, recovery));
        Self { halves, ..self }
    }

    /// Makes one reclaim of the transport where a poll of the driver asked for it since the last call, whatever the count of polls that asked, and returns at once where none asked: the recovery half alone where the reclaim comes in two halves, since each poll's ask made the cleanup half, and the whole reclaim where it does not. The body calls it between two turns, where no call of the driver borrows the transport.
    ///
    /// NO RECOVERY BEHIND A CLOSED ADMISSION: `closed` answers whether admission is closed. The recovery half asks it where a recovery is due, and nowhere else, and begins no recovery where it answers that it is. A transport whose reclaim comes whole is never asked.
    pub(crate) fn reclaim_owed<'a>(&self, closed: impl Fn() -> bool)
    where
        D: Datagrams<'a>,
    {
        if self.owed.replace(false) {
            let mut transport = self.transport.borrow_mut();
            match self.halves {
                Some((_, recovery)) => recovery(&mut transport, &closed),
                None => transport.reclaim(),
            }
        }
    }
}

impl<'t, 'b, P: Port> OnLoan<'t, Burst<'b, P>> {
    /// The port's burst on loan. The burst sets aside the first frame of a post its device may have taken, counts it in the prefix that send returns and is poisoned by it: it refuses every later send until a recovery settles that frame. Its reclaim comes in two halves: the cleanup half, the service of the device with the transmit cleanup, which each poll's ask makes, and the recovery half, the recovery where that service read a reset or a frame stands set aside, which the body makes behind the turn and holds back once admission reads closed. Its word tells the board the burst's own link, copied and never mapped, and, from one copy of the burst's report, which recoveries that report counts, and reads the port's own counts where the board asks.
    pub(crate) fn port(burst: &'t mut Burst<'b, P>) -> Self {
        let loan = Self::new(burst).halved(Burst::tx_returns, |burst, closed| {
            burst.recover_owed(closed);
        });
        Self {
            port: Some(|burst, board| {
                let report = burst.report();
                let recoveries = Recoveries {
                    begun: report.resets,
                    left_up: report.recoveries,
                };
                board.look(burst.link(), recoveries, || burst.port().counts());
            }),
            ..loan
        }
    }
}

/// What the polling side keeps of the lent transport's port: the read a turn's note asked, the end of the counts, the instant of the last read, and the recoveries and the link it last handed on. The loan's word is written here, and a look that writes hands the shell the port's recoveries and its link, with the port's seven members where it read the port or ended its counts. It stands in the frame of the runtime's body and never leaves the polling thread.
pub(crate) struct PortBoard<'s> {
    /// The shell, for the note a call of the counters leaves, for the runtime's clock and for the look's write.
    shell: &'s Shell,
    /// The clock's reading where a turn took a note that is due a read of the port, which no look has made yet: the instant that dates that read.
    asked: Cell<Option<u64>>,
    /// Whether a look found a recovery of the port begun or its link other than up; no read is made from then on.
    ended: Cell<bool>,
    /// The instant of the last read, which is the clock's reading where a turn took that read's note: absent until a first read, and behind the end of the counts.
    read_us: Cell<Option<u64>>,
    /// The port's recoveries and its link as the last look that wrote handed them to the shell: absent until the first look.
    handed: Cell<Option<(Recoveries, Link)>>,
}

impl<'s> PortBoard<'s> {
    /// A board over `shell` on which no read was made yet and no look.
    fn new(shell: &'s Shell) -> Self {
        Self {
            shell,
            asked: Cell::new(None),
            ended: Cell::new(false),
            read_us: Cell::new(None),
            handed: Cell::new(None),
        }
    }

    /// A turn's pickup of the note. THE PORT IS READ ON A NOTE, AT MOST ONCE AN INTERVAL: a turn that takes a note reads the clock behind taking it, so the reading is at or past every instant a caller read ahead of the call that left the note, and that one reading both judges the note and dates the read it asks: the turn asks a read where the board holds no read's instant or the interval lies between that instant and the reading, and a note that asks none is dropped here. A pickup that finds no note makes no clock read of its own; the turn's readings at its drain, at its return and at its idle comparison are made all the same, and the one at its publication where the turn has a report.
    fn begin(&self) {
        if self.shell.take_note() {
            let now_us = self.shell.lock.now_us();
            let due = (self.read_us.get())
                .is_none_or(|read_us| now_us.saturating_sub(read_us) >= PORT_READ_INTERVAL_US);
            self.asked.set(due.then_some(now_us));
        }
    }

    /// The loan's look at its transport's port, directly behind the reclaim the body makes behind a turn: `link` is the port's link as the transport gives it, `recoveries` holds the port's recoveries as the look's one copy of the transport's report counts them, and `read` reads the port's counts. The port stands valid while its link is up and no recovery of it began. A RECOVERY ENDS THE PORT'S COUNTS: the first look that finds the port not valid writes all seven members of the port absent, the six counts and the instant of their read, and no later look reads. A valid port is read where a turn asked, and the instant is the clock's reading where that turn took the note, ahead of the read's first device call. THE LOOK THAT JUDGES THE PORT COUNTS ITS RECOVERIES: a look that writes the seven writes `recoveries` and `link` with them, and a look that writes no seven writes the two alone where they differ from the pair the board last wrote, as they do at the first look; any other look writes nothing.
    #[inline]
    fn look(&self, link: Link, recoveries: Recoveries, read: impl FnOnce() -> PortCounts) {
        let valid = link == Link::Up && recoveries.begun == 0;
        if !self.ended.get() && (!valid || self.asked.get().is_some()) {
            self.write(valid, link, recoveries, read);
        } else if self.handed.get() != Some((recoveries, link)) {
            // A control's planted defect: the look hands the recoveries and the link on with the seven alone.
            #[cfg(test)]
            if planted(Plant::TwoWithTheSevenAlone) {
                return;
            }
            self.hand(None, link, recoveries);
        }
    }

    /// A look's write of the port's seven members, the six counts and the instant of their read, with `link` and `recoveries`: the read of a valid port that a turn asked, dated by the reading that turn took with the note, or the end of the counts of a port that is not valid. The port is read with no lock held, and what the look found then goes to the shell in one write under the lock of the turn's report. `look` tests two words and calls this only for a look that writes the seven: once for each read a turn asked, and once to end the counts. The instants of two reads, each the clock's reading where its turn took the note, stand [`PORT_READ_INTERVAL_US`] or more apart; the port's reads themselves and their writes come later in their turns, and the write that ends the counts waits for no interval. It is marked cold and never inlined, which asks the compiler to keep the port's read and the shell's write out of `look`'s body.
    #[cold]
    #[inline(never)]
    fn write(
        &self,
        valid: bool,
        link: Link,
        recoveries: Recoveries,
        read: impl FnOnce() -> PortCounts,
    ) {
        let seen = if valid {
            let read_us = self.asked.take();
            let counts = read();
            PortRead { counts, read_us }
        } else {
            self.ended.set(true);
            PortRead::default()
        };
        self.read_us.set(seen.read_us);
        self.hand(Some(seen), link, recoveries);
    }

    /// Hands the shell what a look writes, in one write under the lock of the turn's report: `recoveries` and `link`, which the board keeps as the pair it last wrote, and with them `seven`, the port's seven members, where the look read the port or ended its counts. A look that writes no seven calls this where the pair differs from the one the board keeps: at the first look, and behind each recovery that a look which no longer writes the seven finds. It is marked cold and never inlined, as [`write`](Self::write) is.
    #[cold]
    #[inline(never)]
    fn hand(&self, seven: Option<PortRead>, link: Link, recoveries: Recoveries) {
        self.handed.set(Some((recoveries, link)));
        self.shell.port(seven, recoveries, link);
    }
}

/// The driver's side of the loan: each call borrows the transport for that call alone.
impl<'a, D: Datagrams<'a>> Datagrams<'a> for &OnLoan<'_, D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        self.transport.borrow_mut().receive(pool, into, meta)
    }

    fn rx_ring(&self) -> u32 {
        self.transport.borrow().rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.transport.borrow().rx_drawn()
    }

    /// AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: records that a poll asked, for the body's [`OnLoan::reclaim_owed`] to make the reclaim, and makes at once the cleanup half of a transport whose reclaim comes in two halves, so what the device finished returns between the poll's sends and the turn's offers.
    fn reclaim(&mut self) {
        self.owed.set(true);
        if let Some((returns, _)) = self.halves {
            returns(&mut self.transport.borrow_mut());
        }
    }

    fn egress_exceeded(&mut self) -> Poll<Option<u64>> {
        self.transport.borrow_mut().egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.transport.borrow_mut().send(batch)
    }

    fn send_counted(
        &mut self,
        batch: &[Outgoing<'_, 'a>],
        resends: &[u8],
    ) -> Result<usize, DatagramError> {
        self.transport.borrow_mut().send_counted(batch, resends)
    }
}

/// A transport no datagram crosses, in the place of a port: its receive hands in none, and its send takes none of what it is offered, which stays with the driver. A driver over it speaks to no peer and hears none, so its session never opens and each request it is given ends `OwnerUnavailable` or at its deadline. It reports the receive ring of the port it stands in for, so the engine's client holds the control reserve to that ring, as it does over the port itself: a start over the silent transport takes no reserve that a start over the port refuses. It is compiled for the cases alone.
#[cfg(test)]
#[derive(Debug, Clone, Copy)]
pub(crate) struct Silent {
    rx_ring: u32,
}

#[cfg(test)]
impl Silent {
    /// The silent transport in the place of `port`, whose receive ring it reports.
    pub(crate) fn beside<'a>(port: &impl Datagrams<'a>) -> Self {
        Self {
            rx_ring: port.rx_ring(),
        }
    }
}

#[cfg(test)]
impl<'a> Datagrams<'a> for Silent {
    fn receive<'p>(
        &mut self,
        _: &'p PacketPool<'a>,
        _: &mut [Option<PacketLease<'p>>],
        _: &mut [Received],
    ) -> Result<usize, DatagramError> {
        Ok(0)
    }

    fn rx_ring(&self) -> u32 {
        self.rx_ring
    }

    fn rx_drawn(&self) -> u64 {
        0
    }

    fn reclaim(&mut self) {}

    fn send(&mut self, _: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        Ok(0)
    }
}

/// What a case counted across a transport: the datagrams its sends were offered and took, and the datagrams its receives handed in.
#[cfg(test)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) offered: u64,
    pub(crate) taken: u64,
    pub(crate) handed_in: u64,
}

/// A transport with a case's tally of what crosses it: every call goes to the transport as it is, and the tally reads what the transport answered.
#[cfg(test)]
struct Tallied<D> {
    transport: D,
    tally: Tally,
}

#[cfg(test)]
impl<D> Tallied<D> {
    fn over(transport: D) -> Self {
        Self {
            transport,
            tally: Tally::default(),
        }
    }
}

#[cfg(test)]
impl<'a, D: Datagrams<'a>> Datagrams<'a> for Tallied<D> {
    fn receive<'p>(
        &mut self,
        pool: &'p PacketPool<'a>,
        into: &mut [Option<PacketLease<'p>>],
        meta: &mut [Received],
    ) -> Result<usize, DatagramError> {
        let handed_in = self.transport.receive(pool, into, meta)?;
        self.tally.handed_in += handed_in as u64;
        Ok(handed_in)
    }

    fn rx_ring(&self) -> u32 {
        self.transport.rx_ring()
    }

    fn rx_drawn(&self) -> u64 {
        self.transport.rx_drawn()
    }

    fn reclaim(&mut self) {
        self.transport.reclaim();
    }

    fn egress_exceeded(&mut self) -> Poll<Option<u64>> {
        self.transport.egress_exceeded()
    }

    fn send(&mut self, batch: &[Outgoing<'_, 'a>]) -> Result<usize, DatagramError> {
        self.send_counted(batch, &[])
    }

    fn send_counted(
        &mut self,
        batch: &[Outgoing<'_, 'a>],
        resends: &[u8],
    ) -> Result<usize, DatagramError> {
        self.tally.offered += batch.len() as u64;
        let taken = self.transport.send_counted(batch, resends)?;
        self.tally.taken += taken as u64;
        Ok(taken)
    }
}

/// What the transport's owner lends the runtime's body beside the transport: the receive view, the release boards, one for each client in endpoint order, which stand in the owner's frame for the driver's life, and the arena whose `ReadResponse` pool gives the source slots.
pub(crate) struct Parts<'m, P: Platform> {
    pub(crate) view: &'m PacketPool<'m>,
    pub(crate) releases: &'m [Releases],
    pub(crate) arena: &'m BufferArena<P>,
}

/// The source slots of each uploading client of `clients` clients over `arena`: an equal share of the arena's `ReadResponse` buffers, up to the 65,536 a frame's slot index names, with the buffers of a remainder left in the pool. EACH CLIENT PUTS FROM SLOTS OF ITS OWN: an engine client's source slots are its own from its build on, each holding its buffer, so the clients of one slot divide the pool, and a client of a slot of two holds half of it. The share of the one client of a slot of one endpoint is every buffer. The count is the pool's, so a service sets it by sizing that pool for its clients, and no other field of the configuration names it. The configuration's check asks this function whether a share holds a buffer, so the start shares out what the check judged, and the sum of the start's parts sizes each client's slots by it.
pub(crate) fn source_slots(arena: &ValidatedBufferConfig, clients: usize) -> u32 {
    let buffers = arena.pool(PoolKind::ReadResponse).count;
    let share = (u32::try_from(clients).ok()).and_then(|clients| buffers.checked_div(clients));
    share.map_or(0, |share| share.min(1 << 16))
}

/// The places of the start's shard route table: what the driver's build asks for the configuration's slots and clients, a place for the declared shard, which the driver's build holds as its last refusal, ahead of its first turn, and one spare place for each endpoint, none of which the driver's own clients take. The body builds the table with it, and the sum of the start's parts sizes the table by it.
pub(super) fn route_places(config: &Config) -> NonZeroU32 {
    let routes = routes_needed(config.slots.len(), config.clients.len());
    let routes = NonZeroU32::new(u32::try_from(routes).unwrap_or(u32::MAX));
    routes.unwrap_or(NonZeroU32::MIN)
}

/// The bytes the driver of a start from `config` charges for its own records: [`Driver::charge`] at the type of the transport a start lends its driver, a reference to the loan, for the configuration's clients, entries, slots and request slots. The driver's function takes no transport: the type alone sizes its hub and its clients, and a reference has one size whatever transport the loan holds.
pub(super) fn driver_charge(config: &Config) -> usize {
    type Lent<'t> = &'t OnLoan<'t, Burst<'t, EnaPort<'t>>>;
    Driver::<Lent<'_>>::charge(
        &config.clients,
        config.entries,
        config.slots.len(),
        config.request_slots(),
    )
}

/// A case's read of what the body left behind its return, noted in the shell: the data leases the receive view still counts, and the receive boxes that `releases`, the first client's release board, still counts as reserved, read through a fetch core built over that board, which takes none while a driver the body left standing holds it. The call stands behind the body's return and ahead of the release of the pools.
#[cfg(test)]
pub(crate) fn returned(
    shell: &Shell,
    charged: &Charged,
    view: &PacketPool<'_>,
    releases: &Releases,
) {
    let mut budget = EngineBudget::new(usize::MAX);
    let reserved = (charged.endpoint.request_table(&mut budget).ok())
        .and_then(|table| ClientRequests::new(table, releases, &mut budget).ok())
        .and_then(|mut requests| {
            let fetch = charged.config.clients[0].fetch;
            let core = FetchCore::new(fetch, &mut requests, &mut budget).ok()?;
            Some(core.reserved())
        });
    shell.left(LeftBehind {
        data_leases: view.report().data,
        reserved,
    });
}

/// The runtime's body over a lent transport: charges and builds the polling side's storage, builds the source slots, the shard routes and the driver over `transport`, once, under `budget`; calls `lent`; turns the driver until admission closes, making behind each turn that returns the reclaim its polls asked for and calling `between` with the turn's wake time ahead of the wait, where a turn that unwinds has no reclaim behind it; and behind the turn that finds admission closed closes the driver once, as THE STOP CLOSES THE DRIVER ONCE, AHEAD OF THE PORT'S STOP states. The transport stays the caller's throughout, and the driver ends here, closed, or dropped behind a turn's unwind, with every lease it took returned by then.
///
/// # Errors
///
/// The memory's or the driver's stage with its refusal; `lent` was then not called.
#[expect(
    clippy::too_many_arguments,
    reason = "what the transport's owner lends, the boot nonce's source, the starter's signal and the hook between two turns"
)]
pub(crate) fn serve<'m, D: Datagrams<'m>, P: Platform>(
    charged: &Charged,
    shell: &Shell,
    transport: OnLoan<'_, D>,
    parts: Parts<'m, P>,
    budget: &mut EngineBudget,
    mut nonce: impl FnMut(&mut [u8; 16]) -> Result<(), EntropyError>,
    lent: impl FnOnce(),
    mut between: impl FnMut(u64),
) -> Result<(), (Stage, Failure)> {
    let config = &charged.config;
    let memory = |cause| (Stage::Memory, cause);
    // THE POLLING SIDE'S STORAGE IS CHARGED: its records, its list and its two vectors are debited ahead of their allocation, first of what this body charges.
    let mut polling = Polling::new(config.entries, config.idle_sleep_us, budget)
        .map_err(|exceeded| memory(Failure::Budget(exceeded)))?;
    // THE PORT IS READ ON A NOTE, AT MOST ONCE AN INTERVAL: the board stands in this frame, and the loop hands it to the loan's look behind each turn. A loan with no word gets no board, and its turns do nothing for a port.
    let board = transport.port.map(|_| PortBoard::new(shell));
    // EACH CLIENT PUTS FROM SLOTS OF ITS OWN: an equal share of the arena's `ReadResponse` buffers for each client, taken in endpoint order beside the client's release board. A share the arena or the budget refuses refuses the start, and the shares taken ahead of it go back to the pool as this frame drops them.
    let endpoints = config.clients.len();
    let share = source_slots(parts.arena.config(), endpoints);
    let mut peers = Vec::with_capacity(endpoints);
    for releases in parts.releases {
        let sources = (sources(parts.arena, share, budget))
            .map_err(|refused| memory(Failure::Sources(refused)))?;
        peers.push(PeerMemory { releases, sources });
    }
    let routes = ShardRoutes::new(route_places(config), budget)
        .map_err(|exceeded| memory(Failure::Budget(exceeded)))?;
    // The configuration's checks leave one slot that lists each client once under a shard number. A list that holds a zero, which those checks refuse, is no slot list of the driver's.
    let slots = (config.slots()).ok_or((Stage::Driver, Failure::Driver(DriverError::Slots)))?;
    let mut driver = Driver::new(
        DriverConfig {
            clients: &config.clients,
            entries: config.entries,
            limits: config.limits(),
            // THE SLOT'S SHARD IS DECLARED: the list is the configuration's, under its declared number.
            slots: &slots,
            // The configuration's member of the closed set, read here once. Over the one slot it places every key in that slot.
            key_function: config.key_function.function(),
            // The session policy is the configuration's own two values, which its checks judged ahead of every stage.
            policy: config.policy(),
        },
        DriverMemory {
            receive: parts.view,
            endpoint: charged.endpoint,
            peers,
            routes: Arc::new(routes),
        },
        &transport,
        &[KeyEntry {
            principal: config.principal,
            key: config.key.bytes(),
        }],
        config.key_epoch,
        budget,
        // The driver draws one boot nonce for each client it builds, each from the start's fill, and refuses a fill that hands two of its clients one nonce.
        &mut nonce,
    )
    .map_err(|refused| (Stage::Driver, Failure::Driver(refused)))?;
    // A rekey names the configuration's one principal and draws its boot nonces from the start's fill.
    let mut rekey = |driver: &mut Driver<'m, _>, asked: Rekey| {
        let keys = [KeyEntry {
            principal: config.principal,
            key: asked.key(),
        }];
        let answered = driver.rekey(&keys, asked.key_epoch(), &mut nonce);
        #[cfg(test)]
        let answered = answered.and_then(|()| torn());
        decided(answered)
    };
    #[cfg(test)]
    if planted(Plant::AwaitsReady) {
        // The planted wait's turns make their reclaims as the loop's do.
        let mut between = |until_us| {
            transport.reclaim_owed(|| shell.lock.closed());
            if let Some(board) = &board {
                transport.look(board);
            }
            between(until_us);
        };
        polling.await_ready(&mut driver, shell, board.as_ref(), &mut rekey, &mut between)?;
    }
    // A case's witness of the bytes the start charged: the budget's use behind the driver's build, the start's last charge, noted ahead of what the body tells its starter.
    #[cfg(test)]
    shell.charged(budget.used());
    lent();
    // A TURN'S UNWIND IS CAUGHT: the serving loop runs inside one catch, entered once, and a turn marks its own unwind, so a turn that returns costs nothing for either. The assertion of unwind safety covers what this frame does behind a caught unwind: it contains the shell, whose lock is taken as it stands, and returns, which drops the driver and the polling side as an unwind through this frame would.
    let unwound = Cell::new(false);
    let served = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        while let Some(until_us) = marked(&unwound, || {
            polling.turn(&mut driver, shell, board.as_ref(), &mut rekey)
        }) {
            // AN ANSWER COMES AHEAD OF THE PORT'S RECOVERY: the turn has published what it decided and holds no lock of the table's, so the reclaim its polls asked for runs here, once, ahead of the thread's wait. NO RECOVERY BEHIND A CLOSED ADMISSION: the call reads admission where a recovery is due, and begins none where it reads admission closed.
            transport.reclaim_owed(|| shell.lock.closed());
            // THE PORT IS READ ON A NOTE, AT MOST ONCE AN INTERVAL: the loan's look stands directly behind the reclaim, where a recovery of the port runs, so it sees this turn's recovery, reads no port whose link is not up, and holds no answer of the turn behind a read.
            if let Some(board) = &board {
                transport.look(board);
            }
            // A case's witness of the received fragments the engine holds: the receive view's data leases as this turn left them.
            #[cfg(test)]
            shell.leased(parts.view.report().data);
            // A case's witness of the session the client's activating READYs left: the driver's row of the first endpoint as this turn of the serving loop left it. A turn of the planted start's wait writes none.
            #[cfg(test)]
            shell.peered(driver.peers().next());
            between(until_us);
            shell.lock.idle(until_us);
        }
    }));
    if let Err(payload) = served {
        // An unwind of the work between two turns is none of a turn's: it goes on with its own payload, as an unwind of the body outside this loop does.
        if !unwound.get() {
            std::panic::resume_unwind(payload);
        }
        // A turn unwound: the runtime is contained here, with no supervisor asked, and no further turn runs. WAKE FIRST: the containment stands ahead of the payload's drop, whose destructor is not the runtime's code; the storage tree's catch holds a destructor that panics. The body then returns, so the ordered release makes the port's stop and releases a stage only behind its proof.
        shell.contain();
        let _ = crate::storage::contain(move || drop(payload));
        // No closing call behind a turn's unwind: the close would run the engine over a driver whose turn may have stopped between two of its writes. The driver is dropped as the turn left it.
        return Ok(());
    }
    // A control's planted defect: the driver's destructor does not run, so the leases it holds stay out.
    #[cfg(test)]
    if planted(Plant::DriverKept) {
        std::mem::forget(driver);
        return Ok(());
    }
    // A control's planted defect: the driver is dropped with no closing call.
    #[cfg(test)]
    if planted(Plant::Unclosed) {
        return Ok(());
    }
    // THE STOP CLOSES THE DRIVER ONCE, AHEAD OF THE PORT'S STOP: the engine hands the transport the CANCEL of each get it had not decided, and each frame of an earlier give-up it still held due. A CANCEL the engine dropped for want of a session and a send the transport refused stay unsent, and a send it failed is lost; nothing here waits for any of them or reads the report of the sends. NO RECOVERY BEHIND A CLOSED ADMISSION: where the call behind the last turn held a due recovery back, the port's burst answers each frame of this close `RecoveryDue`, so none leaves.
    let _ = driver.close(shell.lock.now_us());
    Ok(())
}

/// Runs `turn` and sets `unwound` where it unwinds: the mark by which the serving loop's one catch tells a turn's unwind from an unwind of the work between two turns. A turn that returns costs nothing for it: the mark is a borrow, forgotten behind the turn's return.
fn marked<R>(unwound: &Cell<bool>, turn: impl FnOnce() -> R) -> R {
    struct Mark<'m>(&'m Cell<bool>);
    impl Drop for Mark<'_> {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    let mark = Mark(unwound);
    let turned = turn();
    std::mem::forget(mark);
    turned
}

/// The polling side's decision of a rekey behind the driver's answer.
///
/// # Panics
///
/// For an error inside the commit, which leaves the clients under two keys, and for a refusal of a key set that one principal and one key of 32 bytes cannot draw. Each is a defect. The panic unwinds the turn, so the serving loop contains the runtime and runs no further turn, and the rekey's caller reads `Unknown`.
fn decided(answered: Result<(), RekeyFailed>) -> Decided {
    let refused = match answered {
        Ok(()) => return Decided::Done,
        Err(RekeyFailed::Refused(refused)) => refused,
        Err(RekeyFailed::Torn { endpoint, error }) => {
            panic!("endpoint {endpoint} refused the rekey its check passed: {error:?}")
        }
    };
    match refused {
        RekeyRefused::Busy { live } => Decided::Live(live),
        RekeyRefused::Draw(error) => Decided::Draw(error),
        RekeyRefused::Client { endpoint, error } => match error {
            RekeyError::Busy { census } => Decided::Live(census.live()),
            RekeyError::Keys(KeyError::SameEpoch { .. }) => Decided::SameEpoch,
            RekeyError::Keys(error) => {
                panic!("endpoint {endpoint} refused one principal's key: {error:?}")
            }
        },
    }
}

/// The driver's answer to a rekey that committed or, under the planted defect, the answer of a commit its first client refused.
#[cfg(test)]
fn torn() -> Result<(), RekeyFailed> {
    match planted(Plant::RekeyTorn) {
        false => Ok(()),
        true => Err(RekeyFailed::Torn {
            endpoint: 0,
            error: RekeyError::Keys(KeyError::SameEpoch { epoch: 0 }),
        }),
    }
}

/// A deliberate defect a negative control plants in the polling side, one at a time on the polling thread.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Plant {
    /// The start waits for an owner's READY before it tells its starter.
    AwaitsReady,
    /// A terminal the driver decided is stamped with its request's deadline.
    DeadlineStamped,
    /// The stop ends each put the driver holds `NotStarted`: the polling side hands the driver a copy of each put's buffer and keeps the start's own for that terminal.
    StopNotStarted,
    /// The polling side reports each terminal and each retirement under the key of an earlier request of its entry.
    StaleKey,
    /// The driver refuses the first start it is offered, once.
    Untaken,
    /// The driver refuses the first start it is offered, once, and the polling side returns that start under the key of an earlier request of its entry.
    UntakenStale,
    /// The polling side reports each terminal over a buffer of its own in place of its start's.
    OtherBuffer,
    /// The body returns without running its driver's destructor.
    DriverKept,
    /// The body drops its driver with no closing call.
    Unclosed,
    /// The polling side reports each endpoint's row with no active session.
    RowsIdle,
    /// The look at the port hands its recoveries and its link to the shell only where it writes the port's seven members.
    TwoWithTheSevenAlone,
    /// The start reads no mark of the boot and lays none.
    Unmarked,
    /// A turn of the serving loop panics behind its starts, ahead of the driver's turn.
    TurnPanics,
    /// The driver's rekey answers a commit with the error of one its first client refused.
    RekeyTorn,
    /// The shell's supervisor asks the rig's supervisor with no containment told: no request is ended and no caller woken.
    OmitsTheWake,
}

#[cfg(test)]
thread_local! {
    /// The defect planted on this polling thread.
    pub(crate) static PLANT: std::cell::Cell<Option<Plant>> = const { std::cell::Cell::new(None) };
}

/// Whether `plant` stands on this thread.
#[cfg(test)]
pub(super) fn planted(plant: Plant) -> bool {
    PLANT.get() == Some(plant)
}

/// `row` as the driver gives it, or, under the planted defect, with no active session.
#[cfg(test)]
fn observed(mut row: driver::PeerRow) -> driver::PeerRow {
    if planted(Plant::RowsIdle) {
        row.session.active = None;
    }
    row
}

/// `terminal` as the driver decided it, or, under the planted defect, stamped with its request's deadline.
#[cfg(test)]
fn stamped(mut terminal: driver::Terminal, deadline_us: u64) -> driver::Terminal {
    if planted(Plant::DeadlineStamped) {
        terminal.decided_us = deadline_us;
    }
    terminal
}

/// `started` as its start carried it, or, under the planted defect, the key of the request its entry held before.
#[cfg(test)]
fn stale(mut started: Started) -> Started {
    if planted(Plant::StaleKey) {
        started.generation -= 1;
    }
    started
}

/// `submit` as its start carried it, or, under the planted stop, a put's submit over a copy of its buffer, with the start's own buffer beside it for the terminal the planted stop writes.
#[cfg(test)]
fn swapped(mut submit: driver::Submit) -> (driver::Submit, Option<Box<[u8]>>) {
    if !planted(Plant::StopNotStarted) || !matches!(submit.request, driver::Request::Put { .. }) {
        return (submit, None);
    }
    let copy = submit.buffer.clone();
    let kept = std::mem::replace(&mut submit.buffer, copy);
    (submit, Some(kept))
}

/// The planted refusal of a start, taken off this thread so that it stands once: `Untaken` or `UntakenStale`, or `None` where neither stands.
#[cfg(test)]
fn untaken() -> Option<Plant> {
    let plant = (PLANT.get()).filter(|plant| matches!(plant, Plant::Untaken | Plant::UntakenStale));
    if plant.is_some() {
        PLANT.set(None);
    }
    plant
}

/// `terminal` as the driver decided it, or, under the planted defect, the same ending over a buffer of the polling side's own; the start's buffer is dropped with the driver's terminal.
#[cfg(test)]
fn rebuffered(terminal: driver::Terminal) -> driver::Terminal {
    if !planted(Plant::OtherBuffer) {
        return terminal;
    }
    let own = driver::Submit {
        key: [0; 32],
        request: driver::Request::Get,
        intended_us: terminal.intended_us,
        attempted_us: terminal.attempted_us,
        deadline_us: 0,
        buffer: vec![0; 1].into_boxed_slice(),
    };
    driver::Terminal::of(own, terminal.outcome, terminal.decided_us)
}

/// What the polling side holds for one entry of the table: the driver's operation behind the entry's request.
struct Driven {
    /// The key the request's start carried, under which this side reports.
    started: Started,
    id: OperationId,
    /// Whether the admission was published.
    admitted: bool,
    /// Whether the terminal was published; the entry then waits for the engine's request to retire.
    ended: bool,
    /// The request's deadline, for the planted defects.
    #[cfg(test)]
    asked: u64,
    /// Under the planted stop, the buffer a put's start came with, while the driver holds a copy of it.
    #[cfg(test)]
    kept: Option<Box<[u8]>>,
}

/// The polling side of one runtime: the operations the driver holds for the table's entries, and the turn that moves requests in and terminals out.
pub(crate) struct Polling {
    /// The driven request of each entry, by the entry's number, which a cancel names.
    driven: Box<[Option<Driven>]>,
    /// The entries whose record in `driven` holds a request, each once, in entry order: what a turn's pass reads.
    outstanding: Vec<u32>,
    work: Vec<Work>,
    reports: Vec<Report>,
    idle_sleep_us: u64,
}

impl Polling {
    /// The bytes the allocator is asked for the polling side of a table of `entries`: one record of a driven request for each entry, one place for each entry in the list of the driven ones, and the room of the two vectors a turn fills, its work at twice the entries and its reports at three times. `None` where the count cannot be formed.
    pub(crate) fn bytes(entries: u32) -> Option<usize> {
        let entries = entries as usize;
        let driven = entries.checked_mul(size_of::<Option<Driven>>())?;
        let outstanding = entries.checked_mul(size_of::<u32>())?;
        let work = (entries.checked_mul(2))?.checked_mul(size_of::<Work>())?;
        let reports = (entries.checked_mul(3))?.checked_mul(size_of::<Report>())?;
        (driven.checked_add(outstanding)?)
            .checked_add(work)?
            .checked_add(reports)
    }

    /// A polling side for a table of `entries`, with room for every entry in its list and for a turn's work and reports, so no turn allocates for them. THE POLLING SIDE'S STORAGE IS CHARGED: [`bytes`](Self::bytes) of `entries` are debited to `budget` once, ahead of the four allocations, which ask the allocator for exactly those bytes.
    ///
    /// # Errors
    ///
    /// The budget's refusal, with `budget` unchanged and nothing allocated: for bytes past what the budget has left, and, as a request of `usize::MAX`, for a count that cannot be formed.
    pub(crate) fn new(
        entries: u32,
        idle_sleep_us: u64,
        budget: &mut EngineBudget,
    ) -> Result<Self, EngineBudgetExceeded> {
        let Some(bytes) = Self::bytes(entries) else {
            return Err(EngineBudgetExceeded {
                limit: budget.limit(),
                used: budget.used(),
                requested: usize::MAX,
            });
        };
        budget.charge(bytes)?;
        let entries = entries as usize;
        Ok(Self {
            driven: (0..entries).map(|_| None).collect(),
            outstanding: Vec::with_capacity(entries),
            work: Vec::with_capacity(2 * entries),
            reports: Vec::with_capacity(3 * entries),
            idle_sleep_us,
        })
    }

    /// The bytes this side's four allocations hold, by their own lengths and capacities.
    #[cfg(test)]
    pub(crate) fn allocated(&self) -> usize {
        self.driven.len() * size_of::<Option<Driven>>()
            + self.outstanding.capacity() * size_of::<u32>()
            + self.work.capacity() * size_of::<Work>()
            + self.reports.capacity() * size_of::<Report>()
    }

    /// One turn: takes the table's work under the lock, submits each started request to `driver` and passes each cancel on, has `driver` decide the rekey the drain claimed at its place among them, takes the note a call of the counters left where the lent transport has a port and so a `board`, reading the clock there where it took one, turns the driver at the turn's time with the lock released, records the driver's counters as the turn left them and, where the turn could have changed one, each endpoint's row, in a report that counts the turn, writes a decided rekey's decision in a section of its own, publishes under the lock what the turn decided, each admission, each terminal and each retirement under its start's key, and then adds the count of the reports the table refused. As its last act it reads the clock once and folds its length into the longest turn the snapshot states: A TURN'S LENGTH ENDS AT ITS RETURN. Returns the time the thread waits to at the latest, or `None` once admission is closed.
    ///
    /// THE THREAD'S SLEEP HAS A PERIOD OF ITS OWN: the returned time is the earlier of the driver's own returned time and this turn's time plus the thread's period, [`OUTSTANDING_PERIOD_US`] while the driver holds an operation and the idle period while it holds none. The driver's time alone is no bound: it sees no datagram behind a receive that returned none and no buffer the device returned.
    pub(crate) fn turn<'m, D: Datagrams<'m>>(
        &mut self,
        driver: &mut Driver<'m, D>,
        shell: &Shell,
        board: Option<&PortBoard<'_>>,
        rekey: &mut dyn FnMut(&mut Driver<'m, D>, Rekey) -> Decided,
    ) -> Option<u64> {
        let (now_us, closed) = shell.lock.drain(&mut self.work);
        if closed {
            #[cfg(test)]
            if planted(Plant::StopNotStarted) {
                self.end_puts_not_started(shell, now_us);
            }
            return None;
        }
        let mut unreturned = 0;
        // The decision of the rekey this turn claimed.
        let mut rekeyed = None;
        // The places of the list this turn's starts have moved.
        let mut moved = 0;
        for work in self.work.drain(..) {
            match work {
                Work::Start { started, submit } => {
                    #[cfg(test)]
                    let asked = submit.deadline_us;
                    #[cfg(test)]
                    let (submit, kept) = swapped(submit);
                    // The table judged the request by the driver's own limits, hands on none at or past its deadline at this turn's time, and frees an entry only behind the retirement this side reports once the driver's operation is gone, so the driver's table of as many entries has room and takes what the table started. A start the driver refuses all the same goes back to the table whole, under its key, and waits in its entry for a later turn; where the table refuses the return, which no path of a service reaches, the start is counted with the turn's refused reports and ends here with its buffer, as A REFUSED REPORT ENDS WITH ITS TURN states.
                    #[cfg(not(test))]
                    let (offered, back) = (driver.submit(submit, now_us), started);
                    #[cfg(test)]
                    let (offered, back) = match untaken() {
                        Some(plant) => {
                            let cause = driver::Refusal::Busy;
                            let mut back = started;
                            if plant == Plant::UntakenStale {
                                back.generation -= 1;
                            }
                            (Err(driver::Refused { cause, submit }), back)
                        }
                        None => (driver.submit(submit, now_us), started),
                    };
                    let id = match offered {
                        Ok(id) => id,
                        Err(refused) => {
                            match shell.lock.unstarted(back, refused.submit) {
                                Ok(()) => {
                                    #[cfg(test)]
                                    shell.returned();
                                }
                                Err(_) => unreturned += 1,
                            }
                            continue;
                        }
                    };
                    let driven = Driven {
                        started,
                        id,
                        admitted: false,
                        ended: false,
                        #[cfg(test)]
                        asked,
                        #[cfg(test)]
                        kept,
                    };
                    // A TURN VISITS THE REQUESTS IT DRIVES: an entry joins the list where its record stood empty, at its place in entry order, so the list holds each driven entry once and never more entries than the table has. The entries above it move up one place. A turn's starts move fewer places than the table has entries: a start whose move would reach that count, and each start behind it, writes its record alone, and the turn lists them below.
                    let empty = (self.driven[started.entry as usize].replace(driven)).is_none();
                    if empty && moved < self.driven.len() {
                        let below = |entry: &u32| *entry < started.entry;
                        let at = self.outstanding.partition_point(below);
                        moved += self.outstanding.len() - at;
                        if moved < self.driven.len() {
                            self.outstanding.insert(at, started.entry);
                        }
                    }
                }
                Work::Cancel { started } => {
                    // ONE ANSWER A START, UNDER THE START'S KEY: a cancel names the start whose key it carries, and no later request of its entry.
                    if let Some(driven) = &self.driven[started.entry as usize]
                        && driven.started == started
                    {
                        driver.cancel(driven.id);
                    }
                }
                // The table wrote the expiry and woke its waiters inside the drain.
                Work::Expired { .. } => {}
                // ORDERED WITH THE SUBMITS: the driver holds each earlier request that has not ended and none of the later ones, which this turn hands it behind the decision.
                Work::Rekey(asked) => rekeyed = Some(rekey(driver, asked)),
            }
        }
        #[cfg(test)]
        let mut visited = 0;
        // A turn whose starts would have moved as many places as the table has entries lists what it drives anew, in one read of the records in entry order, so a burst of starts costs a turn's list no more than that read beside its moves and one search for each start it listed.
        if moved >= self.driven.len() {
            #[cfg(test)]
            {
                visited += self.driven.len() as u64;
            }
            self.outstanding.clear();
            let records = self.driven.iter().zip(0..);
            let driven = records.filter_map(|(record, entry)| record.is_some().then_some(entry));
            self.outstanding.extend(driven);
        }
        if let Some(board) = board {
            board.begin();
        }
        // A control's planted panic: the turn unwinds with its starts handed to the driver.
        #[cfg(test)]
        assert!(!planted(Plant::TurnPanics), "the planted panic of a turn");
        let due_us = driver.turn(now_us);
        // A TURN VISITS THE REQUESTS IT DRIVES: the pass reads the record of each listed entry, in entry order, and moves down the list, in that order, each entry whose retirement it does not report. It reads the list and the records through slices of its own, whose places and lengths stand across the driver's calls, where a field's are read again at each.
        let (listed, records) = (&mut self.outstanding[..], &mut self.driven[..]);
        let mut kept = 0;
        for at in 0..listed.len() {
            #[cfg(test)]
            {
                visited += 1;
            }
            let entry = listed[at];
            let slot = &mut records[entry as usize];
            // An entry is listed while its record stands; one with no record has nothing to report and leaves the list.
            let Some(driven) = slot else { continue };
            let started = driven.started;
            #[cfg(test)]
            let started = stale(started);
            if !driven.ended {
                if !driven.admitted
                    && let Some(admitted_us) = driver.admitted_us(driven.id)
                {
                    driven.admitted = true;
                    self.reports.push(Report::Admitted {
                        started: driven.started,
                        admitted_us,
                    });
                }
                if let driver::Taken::Done(terminal) = driver.take(driven.id) {
                    #[cfg(test)]
                    let terminal = rebuffered(stamped(terminal, driven.asked));
                    driven.ended = true;
                    self.reports.push(Report::Ended { started, terminal });
                }
            }
            if driven.ended && driver.retired(driven.id) {
                self.reports.push(Report::Retired { started });
                *slot = None;
            } else {
                listed[kept] = entry;
                kept += 1;
            }
        }
        self.outstanding.truncate(kept);
        #[cfg(test)]
        shell.visited(visited);
        // A TURN'S COUNTERS STAND AHEAD OF ITS TERMINALS: the engine's counters and each endpoint's row as this turn left them are recorded first, in one report, with the starts the table would not take back, so a caller that holds a completion this turn publishes reads counters and rows that hold the turn.
        // THE ROWS ARE READ WHERE A TURN COULD HAVE CHANGED ONE: the driver's word is asked once a turn, and a turn under a false word hands the report no rows, so the report keeps the rows it holds, which are the driver's.
        let changed = driver.peers_changed();
        let rows = driver.peers();
        #[cfg(test)]
        let rows = rows.map(observed);
        let mut rows = changed.then_some(rows);
        let rows = (rows.as_mut()).map(|rows| rows as &mut dyn Iterator<Item = driver::PeerRow>);
        shell.report(driver.counters(), rows, unreturned);
        // A rekey's caller that reads its answer reads the counters and the rows of the turn that decided it, and so does the caller of a request this turn ends.
        if let Some(decided) = rekeyed {
            shell.lock.decide_rekey(decided);
        }
        // ONE ANSWER A START, UNDER THE START'S KEY: the table refuses none of a turn that reports each start once, and takes back every start this turn returned.
        let refused = shell.lock.publish(&mut self.reports);
        // A REFUSED REPORT ENDS WITH ITS TURN: the table handed each refused report back whole. This side reported it under its start's key and holds no other key to report it under, so the count is its record and the report is dropped here, outside the lock; its request ends at its deadline by the table's own write, and its entry stays occupied until a proven stop discharges it.
        self.reports.clear();
        if refused > 0 {
            shell.refused(refused);
        }
        // A TURN'S LENGTH ENDS AT ITS RETURN: the turn's last act reads the clock once, behind its publication, its wakes and its count of refused reports, and folds the length from its own time, which the drain read, into the longest turn the snapshot states. The length ends at the reading, so the fold's section, with a wait for the report's lock, is in no turn's length. The reading, the fold's section of the report's lock, its compare and its stores stand behind every other act of the turn, so nothing is added between the drain's reading of the clock and its second read of the word. The reclaim the loop owes the port, the look at the port and the thread's wait stand behind this return and in no turn's length.
        shell.turned(now_us, shell.lock.now_us());
        let period = if self.outstanding.is_empty() {
            self.idle_sleep_us
        } else {
            OUTSTANDING_PERIOD_US.min(self.idle_sleep_us)
        };
        let within = now_us.saturating_add(period);
        Some(due_us.map_or(within, |due_us| due_us.min(within)))
    }

    /// The planted stop: publishes `NotStarted` for each put the driver holds with no terminal, over the buffer the put's start came with, which this side kept aside.
    #[cfg(test)]
    fn end_puts_not_started(&mut self, shell: &Shell, now_us: u64) {
        for slot in &mut self.driven {
            let Some(driven) = slot else { continue };
            let Some(buffer) = driven.kept.take().filter(|_| !driven.ended) else {
                continue;
            };
            let own = driver::Submit {
                key: [0; 32],
                request: driver::Request::Get,
                intended_us: 0,
                attempted_us: 0,
                deadline_us: 0,
                buffer,
            };
            let terminal = driver::Terminal::of(own, driver::Outcome::NotStarted, now_us);
            let started = driven.started;
            self.reports.push(Report::Ended { started, terminal });
        }
        let refused = shell.lock.publish(&mut self.reports);
        assert_eq!(refused, 0, "the planted stop ends the puts this side holds");
    }

    /// The planted start's wait: turns the driver until its first session is active, and gives up behind 2,000 turns. It reads the driver's count of activations, which holds each activation the engine accepted; the control runs it with every owner dark, where no session becomes active.
    #[cfg(test)]
    fn await_ready<'m, D: Datagrams<'m>>(
        &mut self,
        driver: &mut Driver<'m, D>,
        shell: &Shell,
        board: Option<&PortBoard<'_>>,
        rekey: &mut dyn FnMut(&mut Driver<'m, D>, Rekey) -> Decided,
        between: &mut impl FnMut(u64),
    ) -> Result<(), (Stage, Failure)> {
        for _ in 0..2_000 {
            if driver.session_generation(0) > 0 {
                return Ok(());
            }
            if let Some(until_us) = self.turn(driver, shell, board, rekey) {
                between(until_us);
            }
        }
        Err((Stage::Driver, Failure::Awaited))
    }
}

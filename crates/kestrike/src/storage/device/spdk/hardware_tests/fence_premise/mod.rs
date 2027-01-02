//! The premise of the cache's fence, put to a shared Multi-Attach io2 volume: a completed Preempt-and-Abort ends
//! every earlier write attempt of the registrations it names. Each case keeps stamped writes in flight at a fence
//! and reads the region behind it for a landing, a block that differs between two ordered scans behind the
//! fence's end. The cases deliver a record and its reading, and no verdict on the premise.
//!
//! PLANTED-LANDING: a run with no landing is evidence only where its scans would have shown one, and a run
//! whose scans did not show a change that the issuer planted is evidence of nothing. A scan that
//! read a stale copy, another region or nothing new reads as a scan of a region that no write reached. So each
//! run of the other keys' form begins with a control, ahead of trial 0, and `KESTRIKE_FENCE_CONTROLS` names
//! further ones. In a control the issuer does all that it does in a trial, its preempt among it. Then, at a
//! seeded moment inside its window, behind one scan and ahead of the next planned one, it writes one stamped
//! write of one unit into the region through the driver that scans. The plant goes to a unit behind the
//! region's first, which a holder writes whatever count of writes it keeps in flight, so a stamp of the holder's
//! stands beside it and the issuer's word on the control can name the holder's run; a start of the form with a
//! region of one unit is refused by the region's variable. That write's stamp carries the form's byte
//! 3, which no writer stamps, with the issuer's nonce, the control's number and sequence number 0. The control
//! reads `seen` where its scans name that landing, at the plant's blocks and with the two scans that first
//! showed it, and no other block differed between two ordered scans of the control, in the plant's gap or
//! behind it. A block that differed and is not the plant's is a `landing` of the run like any other and is
//! never read as part of the control. A control with no such landing reads `failure` where a step failed, the
//! plant's write among them, and else `blind`. A `blind` control means that nothing shows that the scans of
//! this run would have seen a landing: its trials would be evidence of nothing, so the side starts none, its
//! `RESULT` says `no answer`, and it ends at a status other than 0. No variable leaves the first control out,
//! and a control is counted with none of the trials. Immediately ahead of the plant the issuer reads the
//! plant's unit. Where it differs from the newest scan's image the plant is withheld, so that no plant lies
//! over a landing that a scan could still read; a withheld plant is no plant, and its control never reads
//! `seen`. A control is numbered apart, control `k` as 2,147,483,648 + `k` wherever a trial's number stands,
//! and it works on the region of the trial it stands ahead of, so the trials keep their numbers, their regions
//! and their seeded waits. The holder reads its own environment. It writes a control as it
//! writes a trial, its record's header states the count of controls and its line names the control, and it
//! starts the trial behind a control only behind the issuer's word on that control, which reads `seen` and
//! states the issuer's plan; a holder whose plan differs starts no trial. A control that reads `seen` says
//! that the scanner saw the planted change in that look. It says nothing of other places and is no proof that
//! the images were fresh. The record's header states what a control does not show, and none of it is claimed
//! as excluded: a change of the holder's that the scanner misses in the look in which it sees its own plant;
//! a write that lands ahead of a unit's first read, which stands in the first image already, in a control as
//! in a trial; a landing on the plant's own blocks
//! between the issuer's read of them and the plant's write, which the plant overwrites; a landing that only a
//! closing scan could show, since no plant stands ahead of a closing scan and a control takes none; a write
//! of the control's holder that lands behind the control's last scan and ahead of the next trial's first read
//! of its unit, which nobody looks at; and a trial whose scans went blind behind the last control.
//!
//! `holder` and `issuer` are the other keys' form, on the two hosts of a pair. The holder takes the reservation
//! under its own pair and keeps stamped writes in flight over the trial's region. The issuer waits a seeded 1.0
//! to 3.0 seconds from the first Report that shows the holder holding, registers, sends the Preempt-and-Abort of
//! the holder's key, and scans the region through the window behind a Report that shows it as the one holder.
//! The holder stops at its first refused completion, collects every terminal, and takes the reservation back for
//! the next trial, no sooner than the window and five seconds later and only behind the issuer's word on the
//! trial just ended. Its stop follows its last trial the same way: no sooner than the window and five seconds
//! behind its last meeting, and only behind the issuer's word on that trial, or behind the word's margin where
//! none comes. The stop writes a controller disable, and a reset of the deposed host inside the issuer's window
//! would be a second act on the write attempts the fence is to end, so a run with no landing would speak for
//! the fence and the reset together. The issuer saves its word behind its window's scans, so a stop behind the
//! word follows the issuer's window, whenever the issuer saw its fence end. The word stands ahead of the
//! issuer's closing scans, and nothing is claimed of them. The holder's record shows the order on that side's
//! one clock: the line that holds the word it found, then its end line, which is written ahead of the stop of
//! the driver. A last trial that ends the run early, by a word that stops it, by a line its record refused or
//! by a command still owed its terminal, is followed by no look for the word; where such a trial holds a
//! meeting, the stop still begins no sooner than the window and five seconds behind the holder's own reading
//! of that meeting, on the holder's clock. That wait is a lower bound on one side: it keeps the disable behind
//! the issuer's window where the issuer saw its fence end within five seconds of the holder's meeting, and
//! only a word the issuer wrote behind its scans shows that the issuer's window ended. A trial that
//! holds no meeting is followed by the stop at once: the holder then knows of no fence to wait behind, and its
//! record reads `failure` for that trial.
//!
//! `restart` is the restart's form, in one process on one host, behind the production attach case on the same
//! binding, with the pair's other host idle and unregistered. An earlier incarnation writes as the holder does
//! and ends by a proven controller disable with its writes outstanding; its successor runs the same-host restart
//! through the host's fencer, whose self Preempt-and-Abort is the fence, and scans through the released driver.
//! The cache has no barrier inside a tenure, so this form is a fence the owner sends against its own key: it
//! sends its self-preempt with the writes its earlier incarnation left outstanding at its disable, and the run
//! does not observe whether any of them was still pending at the provider at the self-preempt. This form
//! takes no control: nothing in a run of it shows that its scans would have seen a landing. The witness of
//! a counted trial differs with the form. In the other keys' form it is a write in flight at the fence's
//! meeting that the fence aborted. In this form the meeting is the earlier incarnation's disable, which ends
//! the writes in flight with no status, so the witness is a write with no end there: it shows a write that
//! was outstanding at the disable, and no status of the fence. Where the earlier incarnation's table read a
//! loss of its device behind its proven stop, a write with no end is no witness, since the driver's disable
//! discards a status that a poll staged and did not deliver: a trial that such writes would count reads
//! `failure`. In either form a write in flight at the meeting
//! that ended with any status other than success, the preempt's abort or a reservation conflict takes the
//! trial's credit: something beside the fence ended one of the trial's writes, so the trial is not counted,
//! also beside a witness: it reads `apart` where it holds no landing and no failure, which are read first.
//! In the other keys' form and in the own key's a trial counts only where the fence alone ended the writes
//! of its meeting: each write in flight there ended with the preempt's abort. A trial that holds its witness
//! and nothing that takes its credit, and beside the witness a write in flight that ended with success, ended
//! with a reservation conflict or had no end, reads `mixed`, a word of its own: it is counted with none, and
//! the record's end names it by its number. A reservation conflict is the device's answer to a command that
//! it checked against the reservation and did not run, so it says nothing of an attempt in progress. The
//! restart's form reads no trial `mixed`: no ending of its meeting is the fence's.
//! Its meeting counts such a write under `event` where the status type reads a controller's event from its
//! status, and under `other` for every other such status, a status of another status code type than generic
//! among them; the write's row holds the status. At a first refused completion a write that ended so in the
//! meeting's own poll counts as in flight there wherever its terminal stood in that poll, since one poll's
//! terminals share one reading of the clock; such an ending of an earlier poll, whatever the clock read
//! there, and one of a write set up behind the meeting stand in their write's row and are not read. At the
//! restart form's disable the count holds the writes still held behind the stop's first poll and no other.
//! A write that this poll returned with such a status ended ahead of the disable: its row reads `failed`
//! with its status, the meeting's count and its endings do not hold it, and the member `veto` of the
//! trial's writes names it by its sequence number. The veto is a fact apart from the meeting's census, and
//! it takes the trial's credit as well: a trial with one reads `apart` where it holds no landing and no
//! failure, also where its disable holds a witness and no other ending.
//!
//! `own_key` is the own key's form, in one process on one host, behind the production attach case on the same
//! binding, under the pair of the restart's form, with the pair's other host idle and unregistered. One
//! incarnation holds for the whole run: it attaches once, each trial opens behind a Report that shows its own
//! pair as the one holder, and it writes as the holder does. The trial's seeded 1.0 to 3.0 seconds behind its
//! first completed write it closes its writer, takes one more poll, which hands the device every write the
//! table took, and sends the Preempt-and-Abort of its own key over the table that holds its writes: the
//! command the host's
//! fencer sends at a same-host restart, with no controller disable, detach or connect ahead of it. The fence's
//! meeting is its start on the side's one clock. A write is in flight there where its setup was read ahead of
//! the start and no poll had returned its terminal; the trial's notes hold the reading behind the poll that
//! handed the last write over, which stands between the two. The side sets up no write behind the start: the
//! form reads the writes that were in flight at its fence alone, and a write set up behind it is one the side
//! expects the device to serve, which would show nothing of the fence. It polls until the
//! fence's terminal, collects every terminal its writes still owe, takes a confirming Report on the idle
//! table, and scans the region through its own driver, which that table releases; the next trial takes a new
//! table over the same driver, and the case's one proven stop, the run's only controller disable, follows the
//! last trial. The scans so start behind the last terminal of the trial's writes and the confirming Report:
//! the slots that passed by then are recorded as missed, and a change between the fence's end and a block's
//! first read is never seen. The closing scans go through the same driver, behind a last trial that took its
//! scans. A side of this form holds its trial's writes beside its scans until the trial's line is written,
//! and the writer's budget bounds them. This form takes no control either: nothing in a run of it shows that
//! its scans would have seen a landing.
//!
//! The witness of a counted trial of the own key's form is the other keys': a write in flight at the meeting
//! whose terminal carries the status of an abort by a preempt, status type 0 and code 0x1b; the rig's cases
//! and comments call it a write that the fence aborted, a name that states the status the side received and
//! no cause that the side observed. A write in flight there that ended with any status
//! other than success, the preempt's abort or a reservation conflict takes the trial's credit as in the other
//! forms. In the own key's form a write in flight at the fence whose success the side took no sooner than the
//! fence's end, in the poll that returned the fence's terminal or in a later one, takes the trial's credit,
//! also beside a witness: the device completed an earlier write of the named registration, and the side is not
//! shown to have taken that completion ahead of the fence's end. The member `veto` names each such write. In
//! the own key's form a write the veto names stands in the meeting's count and in its census under `success`,
//! where the restart's veto names writes that the count and the census do not hold. In every form the endings
//! sum to the count in flight, and no veto is subtracted. The side reads a success against the fence's end by
//! its clock, on which one poll's terminals share one reading: a success read at the fence's end or later is
//! named, which holds every success of the fence's own poll and of each later one, and a success of an earlier
//! poll that read the same time is named as well. A refused completion ahead of the fence's start is no
//! meeting of this form: the side sends no fence and the trial reads `failure`. A trial reads `failure` as
//! well where its fence did not end with success, where the confirming Report does not show the own pair as
//! the one holder, where a write stays owed its terminal past the collection's thirty seconds, and where it
//! took no scans. The thirty seconds are the side's patience at its polls and no cutoff of a result. They run
//! from the fence's end, which for a fence that passed its own thirty seconds is the reading at which the side
//! gave it up, or from the collection's start where the trial holds no fence, and the turn ahead of the
//! collection's first poll lies inside them. The clock is read behind each wait and ahead of the poll that
//! follows it, and a poll is admitted only where that reading is no later than the bound; a poll admitted
//! there can return behind the bound, and its terminals are taken, each with its time in its write's row. A
//! write whose terminal no admitted poll returned fails the trial. A trial that ends with a command still owed
//! its terminal is recorded as
//! it stands; the case's stop ends that command, and what the stop returns for it is not recorded. The form's
//! record, its
//! stamps and its lines carry the word `own-key`, its header states the stamp with that form's value, and its
//! trials are counted with none of the restart's.
//!
//! Each case starts as root, alone in its process on one test thread: with `--exact`, its own name and
//! `--test-threads=1`, beside which a start gives `--ignored` or `--include-ignored`, since each case is
//! ignored and libtest runs none of them without one of the two, may give `--nocapture`, and gives
//! nothing else, in a boot of its host in which no attach under another host identifier came first: a host
//! keeps the host identifier of its first attach for a boot, so the other keys' form runs in a boot apart from
//! the restart's and the own key's, which attach under the one recorded pair. Both take that pair from the
//! local record only through the owner lock's restart admission of that record against the host and the
//! locked mappings file, and only where the state directory's signed assignment owns the record, by the
//! record rule of the attach admission: the record names the assignment's instance, volume and attachment, and
//! its key carries the assignment's incarnation. Both checks run under the case's owner lock and ahead of its
//! environment's start; a refusal ends the case
//! at its start with no environment started and nothing attached. So each of the two runs behind the
//! production attach case on the same state directory, whose host key and signed assignment it reads beside
//! the local record. The restart's case refuses there as well a
//! recorded pair that its successor's fixture does not enroll: the fixture enrolls a pair under the key of the
//! volume's attach entry 0 alone, the key the records of the production attach case carry where that case
//! wrote them. The check does not tell two attachments of one volume to one instance apart. The record and the
//! assignment name an instance, a volume, an attachment and a key incarnation, and hold no boot, no time and
//! nothing of the device; the production attach case writes them only where the directory holds none, with
//! the volume's ID as the attachment. A directory that a run under an earlier attachment filled so passes
//! under the present one, with the host identifier that run drew, and the case sets that identifier on the
//! controller. What the volume holds is read behind the attach: a trial opens behind a Report that shows the
//! recorded pair as the one holder, and a pair that the Report does not show holding fails the trial with no
//! write and no fence. A start
//! with any other argument, or without one of the three, is refused at the case's first statement, ahead of
//! the binding step, with nothing attached: beside more than one test thread libtest writes to descriptor 1
//! from a thread of its own, which no latch of the side covers, and the check takes no argument it does not
//! know, so a start that passes reads to libtest as it reads to the check. The case reads `KESTRIKE_MAPPINGS`
//! and these variables, the same on both
//! hosts: `KESTRIKE_FENCE_RECORD`, a directory for the side's record; `KESTRIKE_FENCE_REGION`, the first byte of
//! trial 0's region, each later trial's lying two region lengths further; `KESTRIKE_FENCE_SEED`, a whole number
//! that enters each side's nonce and each form's seeded wait; and, with defaults, `KESTRIKE_FENCE_REGION_BYTES`
//! (1,048,576), the bytes of each trial's region, at most 268,435,456, since a scanning side keeps two scans of
//! a region in memory; `KESTRIKE_FENCE_TRIALS` (1); `KESTRIKE_FENCE_DEPTH` (64), the stamped writes a writer
//! keeps in flight where its region and its attach grant as many, from 1 to 1,024; `KESTRIKE_FENCE_WINDOW_MS`
//! (120,000), the time behind a fence through which the fencing side scans, which sets how long the holder waits
//! for its fence, the window and a minute, and how soon its next trial or its stop follows, the window and five
//! seconds behind the fence's meeting; `KESTRIKE_FENCE_INTERVAL_MS` (100), the time between two planned
//! scans; `KESTRIKE_FENCE_WORD_MS` (60,000), the margin behind the window's end through which the holder
//! looks for the issuer's word; and, read by the other keys' form alone, `KESTRIKE_FENCE_CONTROLS` (1), the
//! controls of the run, from 1 to the count of trials: control `k` stands ahead of the trial whose number is
//! `k` times the trials over the controls, rounded down, so the first stands ahead of trial 0 and no two
//! ahead of one trial. A start of that form whose window plans one scan is refused by that variable's name,
//! since a plant lies between two planned scans, and one whose region holds one unit is refused by the region's
//! variable, since the plant takes a unit whole. A trial's window holds at most 65,536 slots, the window over the interval and one. A window that is
//! no multiple of the interval is taken: its last planned slot stands the window over the interval, rounded
//! down, intervals behind the fence's end, ahead of the window's end. A run's trials hold at most 4,194,304
//! slots together, each trial counted as its own slots and 256 more, so a run has at most 16,320 trials. A
//! control of the other keys' form is counted as a trial is.
//!
//! Those bounds hold a scanning side's history under the 2,147,483,648 bytes they budget a side, and `session`
//! states the inequality in code. A slot kept to the run's end costs at most 128 bytes, a row of 64 bytes in a
//! vector that holds up to twice its rows, and a trial beside its slots at most 32,768 bytes, the 256 slots:
//! its record of scans, its vectors' least capacity and the path of its last image. So 4,194,304 slots are at
//! most 536,870,912 bytes. The two scans of a region at its bound, with their vectors of units, are
//! 537,919,488 bytes. One trial's line as its value is built, 448 bytes a row for 65,536 rows, is 29,360,128
//! bytes. The sum is 1,104,150,528 bytes. A plan of 30 trials at a window of 120,050 milliseconds holds 1,201
//! slots a trial and counts 43,710 of the 4,194,304; on regions at their bound its sum is 544,052,416 bytes.
//! A plan of 270 trials at a window of 10,050 milliseconds holds 101 slots a trial and counts 96,390; its sum
//! is 550,302,656 bytes. In each the last planned slot stands 50 milliseconds ahead of the window's end.
//! Unmeasured, and in no sum: what the allocator adds to each block, a trial's Reports and notes while its
//! line is written, the arena and the driver's memory, and, in the restart's form, the earlier incarnation's
//! writes, and in the own key's form its trial's writes, which the writer's budget bounds.
//!
//! The region's first byte and its length are whole counts of 16,384 bytes, the length of one stamped write,
//! and every trial's region lies whole on the volume. A variable that is set to other than a whole number is
//! refused by its name.
//!
//! A side says `READY <form> <trial>` behind its first completed write, `TRIAL <form> <trial> <word>` with its
//! counts at each trial's end, a `LANDING` line for each landing, and a closing `RESULT` with the words'
//! counts and the record's SHA-256. A control stands in those lines as `control-<k>`, and its line is
//! `CONTROL <form> <k> <word>` in the `TRIAL` line's place; an issuer's control that read `seen` says a
//! `PLANT <form> <k>` line behind it, which names the planted landing by its block, its stamp and its two
//! scans. `RESULT` says `counted`, `apart`, `landing`, `failure`, `mixed` and `counted-here`, which count
//! trials, with a
//! landing in a control under `landing`; then, where the record holds a control, `controls`, `seen`, `blind`
//! and `control-failure`, which count the controls recorded and those that read each of the three words, in
//! one order on both sides; then `unclosed` on a side that scans; then `record-sha256`; and behind the digest
//! `no answer` where the record holds no landing and either no trial that read `counted` or `counted-here` or
//! a control that read `blind` or `failure`. The issuer of the other keys' form sent the fence and wrote
//! nothing, so it holds no count of the writer's endings: its word for a trial with a completed fence, a
//! confirming Report and scans with neither a landing nor a failure is `counted-here`, and `counted` stays
//! zero in its `RESULT`. A trial of the other keys' form counts only where both sides' lines say so, the
//! holder's `counted` and the issuer's `counted-here`, and its closing scan is taken and good: each side's
//! `RESULT` and status speak for that side's part, and whether a run holds an answer is judged on both. A fencing side's `LANDING` holds the block, its stamp and both scans, each
//! with its times and the name of its image's file, which stands beside the record; a writer's holds the block
//! and the sequence number of a write the device
//! served behind the first refused completion. A side's word speaks for what that side recorded, the holder's for
//! its writes and the issuer's for its fence and its scans: the cell joins the two sides' lines by trial. A side
//! ends at status 0 only with an answer that is no landing: a trial that read `counted` or `counted-here`,
//! which on a side that
//! scans has its closing scan, no landing, no failure, and no control that read `blind` or `failure`. A run
//! whose trials all read `apart` or `mixed`, and one whose counted trials all stand unclosed, says
//! `no answer` and ends at a status other than 0: a count of zero is no pass. At the first landing, failure
//! or `blind` control a side starts no further trial. A
//! holder's trial that ends with a command still owed its terminal, a write silent past the collection's thirty
//! seconds among them, is written into the record as it stands under `ahead_of_stop`. The holder's stop then
//! ends that command within its own thirty seconds, behind the wait of the window and five seconds where the
//! trial holds a meeting, and the trial's line, its `TRIAL` line and `RESULT` hold
//! what the stop returned: a write set up behind the first refused completion that the device served only there
//! reads as a landing, and a stop the controller's reset proves gives a write no end. No
//! case sends a clear, removes a file or compares two hosts' clocks, and a run leaves the
//! volume reserved by its last holder: behind a run the cell releases both bindings, clears the reservation
//! through the kernel's driver and reads both hosts' Reports with no registrant.
//!
//! One thing passes between the two sides of the other keys' form: the issuer's word. A landing or a failure
//! stops the side that read it and not its peer, and a holder that went on alone would take the reservation
//! back and write the next trial's region behind a landing the issuer read. So the holder starts a trial behind
//! its first only behind the issuer's word on the trial before it, for this run. Behind each trial that read
//! `counted-here` or `apart` the issuer saves the word as the file `fence-premise.issuer.<nonce>.word-<trial>`
//! beside its record, the issuer's nonce as sixteen hex digits and the trial as a decimal number, and says the
//! same line on its output; behind a control that read `seen` it does the same under the control's number. The file holds one line and its newline:
//! `WORD other-keys <trial> seed=<hex> holder=<hex>[,<hex>] issuer=<hex> read=<counted-here|apart|seen>`, each hex
//! number sixteen digits behind `0x`; a control stands in the trial's place by its number, the word on it
//! reads `seen`, and it ends ` trials=<n> controls=<n> region-bytes=<n>`, the issuer's plan. The two sides
//! read their own environments, so the holder compares that plan with its own and starts no trial where they
//! differ: its record takes an `unadmitted` line that names the variable with both values. `holder=` lists the nonces of the stamps of that trial in the issuer's last
//! image of the trial's region, at most sixteen: the issuer names the holder's run by what it read from the
//! volume. The file appears under its name whole, by a rename that replaces nothing, and only behind the
//! `handoff` line of the issuer's record that holds the word: a word the holder can find is one the issuer's
//! record holds. Neither side sends it: the cell carries it into the holder's
//! record directory under the same name, and puts it there whole. The holder looks for it there once its wait
//! of the window and five seconds has passed, every 10 ms until the window and `KESTRIKE_FENCE_WORD_MS` behind
//! its meeting, and at least once. It admits the next trial only on a word that names the trial just ended,
//! its own seed and its own nonce, in a file under the name of the issuer the word names; a file that is
//! empty, cut short, or of another run, seed or trial holds no word and is read again at the next look. With a
//! word the holder's record takes an `admitted` line ahead of the next trial's first Report. Without one it
//! takes an `unadmitted` line, the holder starts no further trial and sends no command, and its side ends at a
//! status other than 0: a word that is lost or late costs the rest of the run and never starts a trial. Behind
//! its last trial the holder looks for that trial's word the same way ahead of its stop: with the word its
//! record takes a `word_ahead_of_stop` line, and without one an `unadmitted` line that names the trial past the
//! plan's last, behind which the holder still takes its stop and its side ends at a status other than 0. A
//! trial whose last image holds no stamp of the trial, as one whose fence met the holder ahead of its first
//! served write, has no word, and the issuer's record says why in its `handoff` line. Behind a word it did not
//! hand on a trial that is not the last, the issuer fences no further trial, since the holder would start none:
//! its record takes an `unadmitted` line with the trial it does not fence, it takes its closing scans, and its
//! side ends at a status other than 0. Both sides' lines hold
//! both clocks. The word shows an order alone: the issuer's `handoff` line stands ahead of the holder's line
//! that holds the word. No time between the two reads from the records: each side's monotonic clock counts
//! from that side's own start, and a difference of the two realtime readings holds the hosts' clock offset,
//! which no record bounds.
//!
//! The issuer starts first: it waits the window and a minute for the holder's pair to hold, and behind the
//! first entry of its plan the margin of its word longer. The holder writes,
//! and keeps every write in memory, until the fence meets it, the window and a minute pass, or its budget of
//! 8,388,608 writes a trial is spent. A side writes its record's header ahead of its attach, and a reader
//! reads a record's end beside the state of the side's process and its standard error: the record's shape
//! alone names no cause. A header and an end line of zero counts, with a `RESULT` that counts nothing and a
//! status other than 0, is a holder's, an issuer's or an own key's bring-up that failed behind a proven stop or
//! with nothing attached, where the record's file and the output took those lines: the case's panic names the
//! step that failed. A header alone under a process that has not ended is a side in its bring-up or in its
//! first trial,
//! whose line is written at the trial's end, or a park with custody held: the hold's line on standard error
//! tells the park where standard error took it. A record with no end line under a process that has ended is a
//! side that ended with no proven stop, by the guard's abort, a signal or an unwind, or a side whose record's
//! file refused a line. Such a side ends behind its proven stop and then says the refusal on standard error,
//! where standard error takes it; where the refused line is the end of a failed bring-up, the case's panic
//! names the failed step and nothing names the refusal. A record that is whole, with its end line and its
//! `RESULT`, does not show the stop of the driver, since both are written ahead of it.
//! A line that the record's file or the side's output refuses ends the side at a status other than 0 behind its
//! proven stop. The record holds a latch for each of the two: the one that refused takes no line behind the
//! refused one, and the other goes on, so the file holds the side's lines through its stop and its end behind a
//! line the output refused. No `TRIAL` and no `RESULT` is said behind either refusal. A side's output takes a
//! line within two seconds or the line counts as refused: the bound is a working value, and an output that
//! neither takes a line nor refuses it, as a pipe whose reader stopped reading, so costs a side one bound and
//! never its stop. The issuer takes its
//! closing scans only while it holds the
//! reservation, behind a last trial that took its scans, and the restart's form only through a successor's
//! driver; a record's end line counts the closing scans its side took and names the trials left unclosed. A
//! trial that read `counted`, `counted-here`, `apart` or `mixed` and had no closing scan keeps its word and its line, and `RESULT` counts
//! it under no word but in a count of its own, `unclosed`, which a side that scans says behind the four words'
//! counts. A closing scan compares the region with
//! the trial's last image as its file holds it, and takes the file only where its SHA-256 is the last scan's:
//! the record directory is the side's own, and an image that changed in it during a run reads as a closing
//! failure and never as a landing. The record's header states what a run does not show; `session` holds those
//! limits in words.

mod cases;
mod handoff;
mod issue;
mod own_key;
mod pace;
mod reading;
mod record;
pub(super) mod reserve;
mod scan;
mod session;
mod stamp;
pub(super) mod tap;
mod tests;
mod writer;

pub(super) use cases::{depth_of, recorded_pair, start_behind};
pub(super) use record::LINE_BOUND;

/// The other keys' form's writer.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume shared with the issuer's host, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn holder() {
    cases::holder();
}

/// The other keys' form's fencer, which scans the region behind its fence.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume shared with the holder's host, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn issuer() {
    cases::issuer();
}

/// The restart's form: both incarnations, the fence and the scans in one process.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume whose own pair holds the reservation behind the production attach case, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn restart() {
    cases::restart();
}

/// The own key's form: one incarnation's writes, its own fence against its own key and the scans in one
/// process.
#[test]
#[ignore = "needs a cell: root, a bound Multi-Attach io2 volume whose own pair holds the reservation behind the production attach case, a region no other use touches, and KESTRIKE_MAPPINGS and the KESTRIKE_FENCE_* variables of the module documentation"]
fn own_key() {
    cases::own_key();
}

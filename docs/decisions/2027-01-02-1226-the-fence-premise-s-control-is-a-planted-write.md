# 2027-01-02. The control of a run of the fence premise's cases is a planted write, and a run without an answer does not end well

The cases `holder` and `issuer` of
`crates/kestrike/src/storage/device/spdk/hardware_tests/fence_premise/` put
END-foreign of `docs/storage-assumptions.md` to a shared volume. The holder
keeps stamped writes in flight, the issuer sends the Preempt-and-Abort of the
holder's key and scans the region behind it, and a block that differs between
two scans is a landing. A run in which no trial shows a landing was read as the
expected run. Nothing in such a run showed that its scans would have seen a
landing on that volume, through that driver, at that pace. A scan that read a
stale copy, another region or nothing new reads the same.

So each run of the two cases begins with a control. In a control the issuer
does all that it does in a trial, its preempt among it, and then writes one
stamped write into the region itself, between two planned scans. The control
reads `seen` only where the scans name that write and no other change. A run
whose control does not read `seen` starts no trial, says `no answer` and ends
at a status other than 0. The head of `fence_premise/mod.rs` states the rule
under the name PLANTED-LANDING.

## Why a planted write and not a trial without the preempt

The plain control is a trial without the preempt: the holder's writes land,
and the scans have to show them. The issuer cannot take it. The reservation is
of the type Exclusive Access, so a host that does not hold it cannot read the
region, and the driver admits the medium only behind a fenced value (`watch`
of `fence_premise/issue.rs`). A control without the preempt would need a
second reader: another reservation type, another driver, or the holder's own
host. It would then show what that reader sees, and the trials' scans are made
by none of those.

The planted write changes nothing on the road of a trial. The issuer waits for
the holder, registers, preempts, takes its confirming Report, opens its medium
and scans, as in every trial. The one step more is a write of one unit through
the driver that scans, at a seeded moment inside the window. Its stamp carries
a value of the form's byte that no writer stamps, so no write of a holder reads
as the plant and the plant reads as no write of a holder.

## What a control leaves open

A control that reads `seen` says that the scanner saw the planted change in
that look. It says nothing of other places, and it is no proof that the images
were fresh. The record's header states each limit below, and none of them is
claimed closed.

- The scanner can see its own plant and miss a change of the holder's in the
  same look. The plant goes through the scanner's own driver, and the holder's
  writes come over the other host's attachment.
- A write that lands ahead of a unit's first read stands in the first image
  already, in a control as in a trial. Neither excludes such a write. The
  boundary is the unit's first read and not the scan's start.
- A landing on the plant's own blocks, between the issuer's read of them ahead
  of the plant and the plant's write, is overwritten by the plant and read as
  the plant.
- No plant stands ahead of a closing scan, and a control takes no closing
  scan, since the trial behind it writes the control's region. A landing that
  only a closing scan could show is not claimed as excluded.
- A write of a control's holder that lands behind the control's last scan and
  ahead of the next trial's first read of its unit is looked at by nobody and
  is written over. From that first read on, the trial's scans read such a late
  write as a landing of their own trial.
- A control speaks for its own window. `KESTRIKE_FENCE_CONTROLS` places
  further controls through a run; a trial whose scans went blind behind the
  last control still reads as a trial with no landing.

## What a run with a control holds beside it

- A region of two units or more. The plant takes one unit whole, and the
  issuer's word on a control names the holder's run by a stamp of the holder's
  in the control's last image. The plant goes to a unit behind the region's
  first, which every holder writes, so such a stamp stands beside it. A start
  with a region of one unit is refused by the region's variable.
- One plan on both sides. The two sides read their own environments, and the
  issuer's word is the one thing that passes between them. So the word on a
  control states the issuer's counts of trials and of controls and the bytes
  of a region, and a holder whose plan differs starts no trial and ends by the
  variable's name. No word passes from the holder to the issuer, so the issuer
  learns of a holder's other plan only by a trial that no holder comes to.

## Three readings that become stricter with it

- A trial counts only where the fence alone ended the writes of its meeting.
  A meeting with a write that the fence aborted and, beside it, a write in
  flight that ended with success, ended with a reservation conflict or had no
  end reads `mixed` and is counted with none. Before, one aborted write
  counted the trial. A reservation conflict is the device's answer to a
  command that it checked against the reservation and did not run, so it says
  nothing of an attempt in progress. The rule holds for the two forms whose
  witness is a write that the fence aborted, the other keys' and the own
  key's. The restart's form keeps its reading: its witness is a write with no
  end at the controller's disable.
- A run that holds no landing and either no trial that read `counted` or a
  control that read `blind` or `failure` says `no answer` and ends at a status
  other than 0. Before, a run whose trials all read `apart`, and a run whose
  counted trial had no closing scan, ended at 0. A count of zero is no pass,
  and a program that reads the status alone would take it for one.
- The issuer of the two cases sent the fence and wrote nothing, so it holds no
  count of the writer's endings. Its word for a trial with a completed fence,
  a confirming Report and scans that found nothing is `counted-here`, where it
  was `counted`, so that no reader takes one side's line for the whole. A
  trial of the two cases counts only where both sides' lines say so, the
  holder's `counted` and the issuer's `counted-here`, and its closing scan is
  taken and good. Each side's `RESULT` and status speak for that side's part.

The restart's form and the own key's form take no control with this decision.
Both scan through the same steps over a driver that their own pair holds, so
each could take the same plant; their loops hold none yet, and their runs show
nothing of whether their scans would have seen a landing.

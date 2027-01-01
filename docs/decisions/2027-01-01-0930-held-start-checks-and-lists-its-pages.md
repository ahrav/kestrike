# 2027-01-01. A held start lets a range into a device's reach only from a named file of its directory, and lists each range it lets in

On a host with no IOMMU that contains its devices, an owner's start that
holds a directory of named files in the hugepage pool, a held start,
checks each range where the pin holds it, ahead of the read of the
range's frame: each page the native library maps, and each arena. The
range is let in only where the kernel's table of mappings shows every
byte of it in a shared mapping of a file that the start's directory
names now, in the directory itself or in one of its `owner.<k>`
directories. Each range that is let in stands in a list in the start's
directory, the file `held-pages`. The code is
`crates/kestrike/src/native/named.rs`, called by the pin
(`crates/kestrike/src/native/pin.rs`), and the environment's
initialization gives the pin the directory ahead of the library's first
page (`crates/kestrike/src/native/env.rs`, `initialize_files`).

The check. The pin opens `/proc/self/maps` once, where the check is
installed, and reads it from its start through that descriptor at each
hold, so the read of the table needs no later open. The lookup of a
mapping's entry opens it below the directory's descriptor at each check,
and a refused open refuses the range. No code of an owner restricts its
file access behind its start today: the crate's one seccomp installer is
compiled for tests alone, as each installer of the tree is, and no
source of an owner calls landlock, chroot, pivot_root or setns; the one
`unshare` outside the cases and the measuring cell, `CLONE_FS` on the
threads of the descriptor walk (`crates/kestrike/src/bind/walk.rs`),
gives a thread its own working directory and restricts no access. A line
of the table gives the mapping's kind, its device and its
inode. The check asks the start's directory, through the descriptor that
holds it and with no link followed, for the entry under the mapping's
name, and passes the mapping where it is shared and that entry is a
regular file on the directory's device whose device and inode are the
mapping's. The text of a path chooses the entry to ask for and decides
nothing. One read of the table ends at the mapping that holds the
range's last byte and reads 16 MiB at most, a limit of the code.

The list. Its first line says for which process it speaks,
`held start <pid> <directory>`: the list of a held start and of no
other kind of process. A held start is an owner's start, or a run of the
soak tool, which holds its start under an owner's lock as an owner does.
Each further line is one part of a range that
lies in one mapping: `<start>-<end> <offset> <name>`, in hexadecimal,
with the offset in the file and the file's name below the directory, as
`arena`, `owner.0/arena` or the name the library gave its file. A range
that lies in two mappings has two lines. The file is one
page of the pool, written through a shared mapping, because a file of
hugetlbfs takes no write call; its text ends at its first zero byte. The
page is taken ahead of the first range. A range's lines stand whole in
the list ahead of the answer that lets the range in. The arena of a
start that pins it ahead of its environment is walked through the check
and into the list where the check is installed, which is ahead of the
read of its frames. A start that refuses a range on that walk ends with
the lines of the ranges ahead of it in its list. The list's own file is
no range of the list. A range
that the library gives back keeps its line: the list holds every range
the start let in.

What the list covers: a held start, an owner's of one volume or of
several ranges and the soak tool's run, on a host whose posture gives a
device frames: the kernel lists no IOMMU unit and VFIO is in its
no-IOMMU mode. What it does not cover:

- A hosted client, a measuring cell and the test builds. They take no
  named file, so nothing installs the check for them and they write no
  list. The cases of the check install it by hand over a scratch pool.
- A writer with the owner's user or root, a cleaner of temporary files
  and a last unmount of the pool. Nothing seals a file: the check reads
  a name where the range is held and cannot hold it afterwards.
- A frame that the host moves behind the end of the process.

New refusals, each a change of behavior for a held start on such a host
and for no other start:

- `Pin(PinError { step: Outside(..) })`: a range that is no shared
  mapping of a named file of the directory, by its addresses and what
  the kernel reads there: a mapping of no file, a private mapping, a
  shared mapping of a file the directory does not name, no mapping, a
  table that did not read or that passed its bound, or a list that is
  full. For a page of the library the start ends as a start does whose
  page hold the pin refused: the environment stays live where its
  initialization had returned, and the refusal counts as one behind the
  library's call. For a range of the start's own it ends ahead of that
  call. A registration that pins its arena refuses at a step of its own,
  `Outside`.
- `Pin(PinError { step: List })`: the list was not laid, for want of a
  page among other causes, ahead of the library's start.
- `Pin(PinError { step: Mappings })`: the table of mappings did not
  open.
- The judgment of the host's pages for a start of an owner counts one
  page more on a host whose posture gives a device frames
  (`OwnerBudgets::admits`, `Short::Pool`), and its line names the page.

`library_held` of `crates/kestrike/src/soak/marked.rs` counts the list
out, so it still answers whether the library made a file.

A killed start's pages stay while four conditions hold. Each has one who
shows it:

1. The mapping is shared. The check reads it of each range where the
   range is held.
2. The name stays. The check reads the name where the range is held.
   Behind that, the next start's clear removes the names of an earlier
   start only behind its proofs of quiet devices, and a start removes
   its own only where it ended with no device left in reach of memory.
3. Nobody cuts the file. No program of the product truncates a held
   file or punches a hole in one ahead of that proof: the shim marks
   each segment of the library as kept, so the library gives no page
   back while it runs. Nothing stops another hand: a process of the
   owner's user, or root, can cut a file, and the check cannot see it.
4. The pool stays mounted. A start reads, where it opens its directory,
   that the directory stands on a hugetlbfs of the arena's page size and
   on the pool's own file system, and the check reads of each file that
   it stands on the directory's device. That the mount stays is left to
   the host's setup: the last unmount of that file system gives the
   pages back inside the boot, and no start reads or holds the mount
   itself.

What a kill costs. Each killed start keeps the pages of its arena, of
its library's heap and of its list until a next start's proofs clear
them or the host is reset. So each cycle with a kill needs that many
pages more in the pool. A start that finds the pool short of them is
refused and takes no device: at its arena's mapping, with the line that
counts the arena's pages and names the files that stand; at its list,
with `step: List` and error 12, or error 14 where the page is refused at
its fault; at the library's own memory, with the
environment's refusal; and a start of an owner whose host is judged
ahead of its mappings, at that judgment. The check and the list change
nothing of what a next start may do behind an end that is not proven: it
proves the devices quiet or asks for the reboot, as before.

Behind a crash. What stands behind a start that ends with no release is
held by a case that plays that end, and not by the sentence that the
files are named:
`behind_a_first_child_s_crash_each_range_it_let_in_stands_on_its_list_and_in_a_named_file_with_its_bytes`
of `crates/kestrike/src/native/named_tests.rs`. Its first child holds a
start of two ranges with the check installed, is answered for five
ranges as let in and for one as refused, and is ended by its own
`abort`. Behind that end the case reads the mark, the five files at
their lengths, the list with one line for each range the child was let
in and none for the refused one, and in each listed file the bytes the
child wrote through the range. A next start with no proof of a quiet
controller is refused by the mark, and a start that goes on takes
another directory; behind both, the crashed start's names, lengths, list
and bytes read as before.

A limit, in the words of the ruling: the clear of an earlier start's
files behind a proof is compiled for test and lab builds alone. This
change leaves that as it is. A build of another kind clears no earlier
start's file, and the pages stay until the host is reset.

The drive's admin requests never reach a device by the caller's pointer.
The owner gives the library a buffer of the ordinary heap for a log page
and for the Host Identifier feature, and the pinned library copies: in
the install's tree (SPDK 25.05.1 at `44b23be7c354` with the patches of
`crates/spdk-sys/native/patches`), `spdk_nvme_ctrlr_cmd_get_log_page_ext`
(`lib/nvme/nvme_ctrlr_cmd.c` line 552), `spdk_nvme_ctrlr_cmd_set_feature`
(350) and `spdk_nvme_ctrlr_cmd_get_feature` (379) allocate by
`nvme_allocate_request_user_copy` (`lib/nvme/nvme.c` 432 to 464), which
takes a buffer of the library's own heap (440), copies the caller's
bytes in for a transfer to the controller (447) and builds the request
over that buffer (451); the completion copies back (412). The case
`the_controller_is_given_the_library_s_buffer_for_a_log_page_and_a_feature_and_never_the_caller_s`
of `crates/spdk-sys/src/admin_copy_tests.rs` holds it over the linked
library with a scripted controller, with the raw admin road as its
control.

Reason: on a host with no IOMMU a device goes on writing the frames it
was given behind the end of the process. The named files keep those
frames from other use, and that was shown for the arena alone: nothing
read where a page of the library's heap lay. The start's options ask the
library for named files in the start's directory; the check reads the
kernel's account of each page instead of the options.

Rejected:

- The descriptor the library holds for a segment. It tells nothing of
  the mapping's kind, reads the library's own record and not the
  kernel's, covers no arena, and needs a new symbol of the shim and so a
  new native install.
- The kernel's query of one mapping by address. It exists from Linux
  6.11 on, and the tree asks for no such kernel; a second road for older
  kernels would be a second mechanism.
- The links under `/proc/self/map_files`. They need a mapping's exact
  bounds, which merge, and give no kind.
- A list in the owner's state directory, or in memory alone. The first
  is a second place that can disagree with the files it names; the
  second leaves nothing behind a kill.

Limits. No device ran for this change, and no case reads a queue base
that a card gives back against the list. The cases of
`crates/kestrike/src/native/named_tests.rs` run over a made ring and a
made library and over mappings of ordinary files in a scratch pool; a
case on real hugepages needs a line of the hardware manifest, which this
change does not touch, so none stands in the tree. No case has a process
that ends and the scripted card in one case: the clear's case has the
proofs over files laid by hand, and the crash's case has the process's
end and no proof. What the initialization does behind the library's
return where its timers refuse is not shown: the one case of this change
that runs the initialization ends each run at a call of the library that
refuses. The list holds one
page of text, and a start that would pass it is refused. The check reads
a mapping and a name at one moment and holds neither.

#!/bin/sh
# Reads the processes that hold a volume's namespace open, ahead of a bind of its controller to vfio-pci.
#
# Usage: bind-holders.sh CONTROLLER|NAMESPACE
#
# CONTROLLER is the kernel's name of the volume's NVMe controller, as `nvme1`, and NAMESPACE that of its one
# namespace, as `nvme1n1`; either names both, since the namespace's name is the controller's followed by `n` and
# the namespace's number. Run it as root with every capability, in the host's PID namespace and user namespace,
# with the host's own /proc and /sys, right before `kestrike-bind --volume`: step 2 of
# docs/runbooks/failover/RB-bind-volume.md is this read, and that runbook states what a line means and what a
# bind beside a holder costs. It refuses another user than root, a /proc whose `self/ns/pid` or `self/ns/user`
# names another namespace than the initial one, a caller without CAP_SYS_PTRACE, a caller with neither
# CAP_SYS_ADMIN nor CAP_CHECKPOINT_RESTORE, and a mount table that does not show the two trees as the host's
# own: /proc named once and as procfs with no `hidepid`, /sys named once and as sysfs, and no mount at or inside
# a process's directory or the block, class or devices tree of /sys.
#
# It prints two headings, the names it looks for and the device numbers it looks for. Behind them it prints one
# line for each descriptor and each memory mapping that is open on one of those devices, by device number, with
# the process it belongs to; one line for each mapping of a file of one of those names, for each thread; one
# line for each file of one of those names that a ring holds registered; one line for each slot of a ring's
# table of registered files that shows no name to match, for each thread; and one line for each error of a scan,
# which starts with the name of the program that failed. It leaves out the two errors that a process which
# ended during the read produces under its own /proc/PID. No scan opens a directory named `net`.
#
# A holder's line starts with a mark, by the scan that printed it. `device confirmed: ` starts a line of the scan
# by device number: the descriptor or the mapping is open on one of the device numbers of the second heading.
# `name match only: ` starts a line of the scan of a task's `maps` and a line of the scan of a ring's registered
# files. A line of `maps` ends in one of the looked-for names behind a `/` or a blank, and in a ring's slot the
# path is that name alone or ends in `/` and that name, each with or without the kernel's mark of an unlinked
# file behind the name. Through Linux 6.13 the kernel prints a ring's slot by the name of the registered file's
# own directory entry, and from Linux 6.14 by the file's path, and the scan matches the last part of either.
# Both scans compare text and no device number, so a file of that name on another device can print with the
# same mark. `no name shown: ` starts a line of the scan of a ring's registered files as well, for a slot whose
# text shows no name to match: `/` and no more, or `/` and the kernel's mark of an unlinked file and no more, as
# the kernel prints a root. The file of such a slot can be any, a node of the volume among them, and
# `kestrike-bind` refuses each bind beside it as `rings-unread`, whichever volume the bind names. The tool
# refuses as well beside a slot whose last part, behind its last `/`, is longer than 4,096 bytes, and the scan
# prints no line for that slot: a pattern that counts a part's bytes costs thousands of times the scan's own for
# each byte of a path another process chose. One run with GNU grep 3.8 over a slot's text of 256 KB, in parts of
# 4,096 bytes, took 53 microseconds a byte with such a pattern and about 10 nanoseconds with the scan's. A
# process can choose a file's name, so behind the mark of a
# line of the scans by text each byte outside printable ASCII prints as `?`, each run of blanks prints as one
# blank, and then the texts `device confirmed:`, `name match only:` and `no name shown:` print as
# `device?confirmed:`, `name?match?only:` and `no?name?shown:`: no carriage return or escape sequence of a name
# redraws the mark on a terminal, and no name puts one of those three texts at the start of a terminal's row. A
# name that holds them in another spelling, as with a capital letter or with no colon, prints as it is. An
# error's line carries no mark. The script makes no read of its own to confirm a name match, so that a read it
# missed never passes for no holder: step 2 of the runbook states the read the operator makes of the mapping
# that a line of `maps` names, which alone confirms such a line. A ring's line names no mapping and has no such
# read.
#
# Exit 0: no line behind the two headings: the four passes, each over one listing of the process table, matched
# no descriptor, mapping, registered file or slot that shows no name, and no scan printed an error that the
# filter keeps. The script reads no program's exit status. Exit 1: at least one line behind the headings, a
# holder's of either mark, a slot's that shows no name or an error's; do not bind.
# Every refusal of the kernel that the tests below do not name ends here, as a scan's error line beside the
# holders found. Exit 2: no scan ran, and one line on standard error says why: the script does not run as root in
# the host's PID and user namespaces with CAP_SYS_PTRACE and one of CAP_SYS_ADMIN and CAP_CHECKPOINT_RESTORE, the
# mount table does not show the two trees as the host's own, the argument names no controller with exactly one
# namespace on this host, a node the read looks for has no device number that could be read, or no node is left
# to look for, as where the device leaves while the script reads its names and numbers.
#
# The read stands for its own moment. It does not see a process that opens the namespace after it, a task the
# host is still starting, a ring that no task holds as a descriptor, a file a ring holds registered through a
# node that the kernel prints under another name than the device's, the files of a ring that is submitting
# while the read runs, which can print its count alone, a mapping made through a node of another name in a
# process whose first thread has exited, a descriptor in flight between two processes over a socket, or a
# kernel-side user such as a mount. The kernel prints another name for a node made under one, on every kernel,
# and, from Linux 6.14, for the device's own node bound over a file of another name and opened there: it prints
# that file's path while the mount stays attached, whose last part the scan does not match. Through Linux 6.13
# it prints such a bound node by the node's own name, where the name fits the kernel's buffer, and the scan
# matches it. The tool's count of open files stands behind the block device and its partitions alone: no count
# stands behind the two character devices. It does not
# see a close or an exit that has not finished its release of the device, or a process that enters the table
# while a pass runs, which that pass's listing may not hold. A scan's program that a signal ends prints no
# error, and the script reads no status, so such a pass can end short with no line. The patterns rest on the GNU
# forms of `find`, `stat`, `grep`, `sed`, `xargs` and `paste`. The filter drops every error line under a /proc/PID that
# ends in one of its two texts, whatever raised it. The check of the device numbers compares two counts and
# pairs no name with its number. The mount table is the text of /proc/self/mounts as the caller's mount
# namespace shows it: a table that is another file system's text reads as the kernel's, and the script tests
# the table by its conditions alone and judges no path it reads against it.

set -u

refuse() {
  echo "bind-holders.sh: $1" >&2
  exit 2
}

[ $# -eq 1 ] || refuse "usage: bind-holders.sh CONTROLLER|NAMESPACE, as nvme1 or nvme1n1"
# A name holds lowercase letters and digits alone, so it is one line and no pattern of the scans.
case $1 in
  *[!a-z0-9]*) refuse "the argument is no controller name, as nvme1, and no namespace name, as nvme1n1" ;;
esac
if printf '%s\n' "$1" | grep -q -x -E 'nvme[0-9]+n[0-9]+'; then
  ns=$1
  ctrl=${1%n*}
elif printf '%s\n' "$1" | grep -q -x -E 'nvme[0-9]+'; then
  ctrl=$1
  ns=
else
  refuse "the argument is no controller name, as nvme1, and no namespace name, as nvme1n1"
fi
# The scans read this process's view of the process table. Another PID namespace than the initial one lists its
# own processes alone, and a /proc that hides processes lists none that the caller may not trace: a holder that
# is not listed prints no error, and the read would exit 0 beside it. So the caller is root, in the initial PID
# namespace and the initial user namespace, with CAP_SYS_PTRACE, bit 19 of its effective set. The kernel names
# each initial namespace by one fixed number; `kestrike-bind` tests the same four.
[ "$(id -u)" = 0 ] || refuse "must run as root"
[ "$(readlink /proc/self/ns/pid)" = 'pid:[4026531836]' ] || refuse "must run in the host's PID namespace"
[ "$(readlink /proc/self/ns/user)" = 'user:[4026531837]' ] || refuse "must run in the host's user namespace"
caps=$(sed -n 's/^CapEff:[[:space:]]*//p' /proc/self/status)
case $caps in '' | *[!0-9a-f]*) caps=0 ;; esac
[ $(( (0x$caps >> 19) & 1 )) -eq 1 ] || refuse "must hold CAP_SYS_PTRACE"
# A mapping's entry under `map_files` is a link, and the kernel lets a caller follow it only with CAP_SYS_ADMIN,
# bit 21, or CAP_CHECKPOINT_RESTORE, bit 40. Without one, the `stat -L` of the scan below prints an error for each
# mapped file of each process, and the read could not end 0.
[ $(( (0x$caps >> 21) & 1 )) -eq 1 ] || [ $(( (0x$caps >> 40) & 1 )) -eq 1 ] ||
  refuse "must hold CAP_SYS_ADMIN or CAP_CHECKPOINT_RESTORE"
# The scans read /proc and /sys as the caller's mount namespace shows them, and a root in the initial PID and
# user namespaces can stand in a mount namespace of its own. A mount over a process's directory hides that
# process with no error, a /proc mounted with `hidepid` can leave processes out of its listing, and a mount over
# a tree of /sys changes the names and numbers the read looks for. So the mount table names /proc once and as
# procfs with no `hidepid`, /sys once and as sysfs, and no mount at or inside a process's directory or the block,
# class or devices tree of /sys, or no scan runs. A second row at either root refuses whatever its type, a
# harmless doubled mount among them, and a row below /proc that is no process's directory counts nowhere. The
# test holds in any mount namespace whose table meets it.
mounts=$(cat /proc/self/mounts 2>/dev/null) || refuse "cannot read the mount table"
mounted() { printf '%s\n' "$mounts" | grep -c -E "^[^ ]+ $1"; }
[ "$(mounted '/proc ')" -eq 1 ] && [ "$(mounted '/proc proc ')" -eq 1 ] ||
  refuse "the mount table must name /proc once, as procfs"
[ "$(mounted '/proc proc ([^ ,]+,)*hidepid=')" -eq 0 ] || refuse "/proc must be mounted without hidepid"
[ "$(mounted '/sys ')" -eq 1 ] && [ "$(mounted '/sys sysfs ')" -eq 1 ] ||
  refuse "the mount table must name /sys once, as sysfs"
[ "$(mounted '(/proc/[0-9]+(/| )|/sys/(block|class|devices)(/| ))')" -eq 0 ] ||
  refuse "no mount may stand at or inside a process's directory or the block, class or devices tree of /sys"
[ -d "/sys/class/nvme/$ctrl" ] || refuse "/sys/class/nvme/$ctrl is no controller of this host"
listed=$(ls "/sys/class/nvme/$ctrl" | grep -x "${ctrl}n[0-9]*")
[ "$(printf '%s\n' "$listed" | grep -c .)" -eq 1 ] ||
  refuse "controller $ctrl lists $(printf '%s\n' "$listed" | grep -c .) namespaces, not 1"
[ -z "$ns" ] && ns=$listed
[ "$ns" = "$listed" ] || refuse "controller $ctrl lists namespace $listed, not $ns"
[ -r "/sys/block/$ns/dev" ] || refuse "/sys/block/$ns/dev cannot be read"
[ -r "/sys/class/nvme/$ctrl/dev" ] || refuse "/sys/class/nvme/$ctrl/dev cannot be read"

want=$(cat /sys/block/$ns/dev /sys/block/$ns/$ns*/dev 2>/dev/null | while IFS=: read -r major minor
  do printf 'block special file %x:%x /proc\n' $major $minor; done
  cat /sys/class/nvme/$ctrl/dev /sys/class/nvme/$ctrl/ng*/dev 2>/dev/null | while IFS=: read -r major minor
  do printf 'character special file %x:%x /proc\n' $major $minor; done)
names=$(ls -d /sys/block/$ns /sys/block/$ns/$ns* /sys/class/nvme/$ctrl /sys/class/nvme/$ctrl/ng* 2>/dev/null |
  sed 's,.*/,,' | paste -s -d '|')
# A partition or a character device whose `dev` could not be read would be looked for by name alone, and a
# descriptor on it would print no line: each name the read looks for has its device number, or nothing is read.
[ "$(printf '%s\n' "$want" | grep -c .)" -eq "$(printf '%s\n' "$names" | tr '|' '\n' | grep -c .)" ] ||
  refuse "of the nodes $names, $(printf '%s\n' "$want" | grep -c .) have a device number that could be read"
# Where the device left behind the tests above, no name and no number was read, and the two counts agree at 0.
# The scan by device number would then match every line: `grep -F` with no pattern text prints each descriptor
# and each mapping of the process table as a confirmed holder. So the read has a name and a number to look
# for, or nothing is read.
[ -n "$want" ] && [ -n "$names" ] || refuse "no node of $ns and $ctrl has a device number that could be read"
# The text of a ring's slot that shows no name to match, as the scan of a ring's registered files finds it and
# as the filter behind the scans by text marks it: `/` and no more, or `/` and the kernel's mark of an unlinked
# file and no more.
unnamed='/(\\040\(deleted\))?'
echo "looks for: $names"; echo "$want" | sed 's, /proc$,,' | paste -s -d ';'
found=$(
{ errors=$( export LC_ALL=C
    { ( find /proc -maxdepth 5 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/fd/*' -print0
        find /proc -maxdepth 3 -name net -prune -o -path '/proc/[0-9]*/map_files/*' -print0 ) |
        xargs -0 -r stat -L -c '%F %t:%T %n' | grep -F "$want" | sed 's/^/device confirmed: /'
      { find /proc -maxdepth 4 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/maps' -print |
          xargs -r grep -H -E "[ /]($names)( \\(deleted\\))?\$"
        find /proc -maxdepth 5 -name net -prune -o -path '/proc/[0-9]*/task/[0-9]*/fd/*' \
          -lname 'anon_inode:\[io_uring\]' -print | sed 's,/fd/,/fdinfo/,' |
          xargs -r grep -H -E "^ *[0-9]+: ((.*/)?($names)(\\\\040\\(deleted\\))?|$unnamed)\$"
      } | sed -E "s#^[^:]*/fdinfo/[0-9]+: *[0-9]+: ($unnamed)\$#!&#" |
        sed -e 's/[^ -~]/?/g; s/ \{2,\}/ /g; s/device confirmed:/device?confirmed:/g' \
          -e 's/name match only:/name?match?only:/g; s/no name shown:/no?name?shown:/g' \
          -e 's/^!/no name shown: /; /^no name shown: /!s/^/name match only: /'
    } 2>&1 >&3 | grep -v -E "/proc/[0-9]+.*: No such (file or directory|process)\$" ); } 3>&1
[ -z "$errors" ] || printf '%s\n' "$errors"
)
[ -z "$found" ] && exit 0
printf '%s\n' "$found"
exit 1

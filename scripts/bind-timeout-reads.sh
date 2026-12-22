#!/bin/sh
# Usage: bind-timeout-reads.sh STATE_DIR VOLUME ADDRESS [ENI]
#
# STATE_DIR is the `--state-dir` of a bind, VOLUME its volume ID, ADDRESS the controller's PCI address and
# ENI the bind's `--eni`. The script performs a read-only inspection.

set -u

refuse() {
  echo "bind-timeout-reads.sh: $1" >&2
  exit 2
}

[ $# -eq 3 ] || [ $# -eq 4 ] || refuse "usage: bind-timeout-reads.sh STATE_DIR VOLUME ADDRESS [ENI]"
dir=$1 id=$2 bdf=$3 eni=${4-}
h='[0123456789abcdef]'
v=${id#vol}
v=${v#-}
case $id:$v in vol*:?*) ;; *) refuse "VOLUME is not vol- or vol and hexadecimal digits" ;; esac
case $v in *[!0-9a-fA-F]*) refuse "VOLUME is not vol- or vol and hexadecimal digits" ;; esac
v=vol-$v
case $bdf in $h$h$h$h:$h$h:[01]$h.[01234567]) ;; *) refuse "ADDRESS is no PCI address, as 0000:00:1f.0" ;; esac
case $eni in '' | eni-?*) ;; *) refuse "ENI is not eni- and hexadecimal digits" ;; esac
case ${eni#eni-} in *[!0-9a-f]*) refuse "ENI is not eni- and hexadecimal digits" ;; esac

rec=$dir/mappings r='' ok=y d=$dir
case $d in /*) ;; *) ok='' d='' && echo "record: refused: $dir is no absolute path" ;; esac
# Inside a chain of directories that root owns and alone can write, only root can replace the entry between
# the `find` that judges it and the `head` that opens it.
while [ -n "$d" ]; do
  [ -n "$(LC_ALL=C timeout 10 find "$d" -maxdepth 0 -type d -user 0 ! -perm /022 2>/dev/null)" ] || ok=''
  if [ "$d" = / ]; then d=''; else d=${d%/*} && d=${d:-/}; fi
done
if [ -n "$ok" ] &&
  [ -n "$(LC_ALL=C timeout 10 find "$rec" -maxdepth 0 -type f -user 0 ! -perm /022 -size -3276767c 2>/dev/null)" ]; then
  if r=$(LC_ALL=C timeout 10 head -c 3276766 -- "$rec"); then
    printf '%s\n' "$r"
  else
    printf 'record: unread: status %s\n' "$?" && r=''
  fi
else
  case $dir in
    /*)
      LC_ALL=C timeout 10 ls -lnd -- "$dir" "$rec" 2>&1
      [ $? = 124 ] && echo "record: listing: passed 10 seconds"
      ;;
  esac
fi

count() { printf '%s\n' "$r" | LC_ALL=C grep -c "$@"; }
b=$(cat /proc/sys/kernel/random/boot_id)
echo "boot now: $b"
if [ -n "$r" ] && { [ -z "$b" ] || [ "$(count '^boot=')" != 1 ] || [ "$(count -x -F "boot=$b")" != 1 ]; }; then
  echo "record: of no boot or of another" && r=''
fi
if [ -n "$r" ] && { [ "$(count '^nvme\.volume=')" != 1 ] || [ "$(count -x -F "nvme.volume=$v")" != 1 ]; }; then
  echo "record: names no one nvme.volume=$v, step 1's volume: no read" && r=''
fi
asked=0
for key in nvme eni; do
  [ -n "$r" ] || break
  case $(count "^$key\.bdf=") in
    0)
      [ "$key" = eni ] || { echo "nvme.bdf: none: no read" && r=''; }
      continue
      ;;
    1) ;;
    *)
      echo "$key.bdf: not one PCI address"
      [ "$key" = eni ] || r=''
      continue
      ;;
  esac
  dev=$(printf '%s\n' "$r" | LC_ALL=C sed -n "s/^$key\.bdf=//p")
  case $dev in
    $h$h$h$h:$h$h:[01]$h.[01234567]) ;;
    *)
      echo "$key.bdf: not one PCI address"
      [ "$key" = eni ] || r=''
      continue
      ;;
  esac
  if [ "$key" = nvme ] && [ "$dev" != "$bdf" ]; then
    echo "nvme.bdf=$dev: not step 1's address $bdf: no read" && r=''
    continue
  fi
  if [ "$key" = eni ] && { [ -z "$eni" ] || [ "$(count '^eni\.id=')" != 1 ] || [ "$(count -x -F "eni.id=$eni")" != 1 ]; }; then
    echo "eni.bdf=$dev: not the ENI of the command as run: no read"
    continue
  fi
  printf '%s driver: %s\n' "$dev" "$(LC_ALL=C readlink -v "/sys/bus/pci/devices/$dev/driver" 2>&1)"
  (printf '%s override: %s\n' "$dev" "$(LC_ALL=C cat "/sys/bus/pci/devices/$dev/driver_override" 2>&1)") &
  asked=$((asked + 1))
done
[ "$asked" -eq 0 ] || sleep 3
echo "override lines asked: $asked"

#!/bin/bash

set -u
LC_ALL=C

refuse() {
  echo "bind-starts.sh: $1" >&2
  exit 2
}

[ $# -eq 1 ] || [ $# -eq 2 ] || refuse "usage: bind-starts.sh SECONDS [SPAN]"
[ "${BASH_VERSINFO[0]}" -ge 5 ] || refuse "needs bash 5 or newer, for EPOCHREALTIME"
[[ $1 =~ ^([0-9]{1,6})(\.([0-9]{1,3}))?$ ]] || refuse "SECONDS is no decimal number of seconds, as 44.1"
whole=${BASH_REMATCH[1]} part=${BASH_REMATCH[3]:-0}
while [ ${#part} -lt 3 ]; do part=${part}0; done
ran_ms=$((10#$whole * 1000 + 10#$part))
[ "$ran_ms" -gt 0 ] || refuse "SECONDS is 0"
span=${2:-20}
[[ $span =~ ^[0-9]{1,4}$ ]] && [ "$((10#$span))" -gt 0 ] || refuse "SPAN is no whole number of seconds from 1 to 9999"
span=$((10#$span))
window_us=$((ran_ms * 1000 / 300))

starts() {
  local key value rest
  while read -r key value rest; do
    if [ "$key" = processes ] && [[ $value =~ ^[0-9]+$ ]]; then
      count=$value
      return 0
    fi
  done < /proc/stat
  return 1
}

starts || refuse "/proc/stat holds no processes line that could be read"
exec {idle}<> <(:) || refuse "no descriptor for the wait"
last=$count
begin=${EPOCHREALTIME/./}
end=$((begin + span * 1000000))
quiet=$begin previous=$begin longest=0 seen=0 samples=0
while [ "$previous" -lt "$end" ]; do
  read -r -t 0.01 -u "$idle" _
  starts || refuse "/proc/stat lost its processes line during the series"
  now=${EPOCHREALTIME/./}
  samples=$((samples + 1))
  if [ "$count" -ne "$last" ]; then
    [ $((previous - quiet)) -gt "$longest" ] && longest=$((previous - quiet))
    seen=$((seen + count - last))
    last=$count
    quiet=$now
  fi
  previous=$now
done
[ $((previous - quiet)) -gt "$longest" ] && longest=$((previous - quiet))

echo "series: $samples readings over $(((previous - begin) / 1000)) ms, $seen starts"
echo "longest span with no start: $((longest / 1000)) ms"
echo "window: $((window_us / 1000)) ms, the $ran_ms ms the command ran over 300"
if [ "$longest" -ge $((window_us * 2)) ]; then
  echo "span: at twice the window or above"
elif [ "$longest" -lt "$window_us" ]; then
  echo "span: below the window"
else
  echo "span: between the window and twice the window"
fi

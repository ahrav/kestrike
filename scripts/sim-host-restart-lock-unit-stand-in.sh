#!/usr/bin/env bash
# The stand-in tests how an inherited flock affects a restart after
# SIGKILL.
#
# usage: sim-host-restart-lock-unit-stand-in.sh SCRATCH_DIR
set -u

dir=$1
unit=restart-lock-stand-in-$$
mkdir -p "$dir"
log=$dir/stand-in.log
: >"$log"

cat >"$dir/holder.sh" <<'EOF'
#!/bin/bash
exec 9>>"$LOCK"
if ! flock -n 9; then
  echo "$(date +%s.%N) start pid=$$ refused" >>"$LOG"
  exit 2
fi
echo "$(date +%s.%N) start pid=$$ lock taken" >>"$LOG"
(
  echo "$(date +%s.%N) child $BASHPID shares the lock" >>"$LOG"
  sleep 8
  echo "$(date +%s.%N) child $BASHPID exits by itself" >>"$LOG"
) &
sleep 1000
EOF
chmod +x "$dir/holder.sh"

systemd-run --user --unit="$unit" -p Type=simple -p Restart=always \
  -p RestartSec=30 -p KillMode=mixed -p TimeoutStopSec=900 \
  --setenv=LOCK="$dir/lock" --setenv=LOG="$log" "$dir/holder.sh"
sleep 2
main=$(systemctl --user show -p MainPID --value "$unit")
echo "$(date +%s.%N) kill -9 $main" >>"$log"
kill -9 "$main"
sleep 34
systemctl --user stop "$unit"
cat "$log"
journalctl --user -u "$unit" --no-pager -o short-precise | cut -d' ' -f3,5-

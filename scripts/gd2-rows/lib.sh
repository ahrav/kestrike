# The helpers of rows.sh, which sources this file. GD2_TREE names the checkout whose tools the rows start, and
# GD2_WORK names the directory the rows keep their days under. Each day is GD2_WORK/days/NAME.
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
tree=${GD2_TREE:?}
work=${GD2_WORK:?}
mkdir -p "$work/days"

# newday NAME [VAR=VALUE ...] writes the day's files with mkday.sh under the given settings.
newday() {
  local name=$1
  shift
  env "$@" TREE="$tree" "$here/mkday.sh" "$work/days/$name"
}

# ctl NAME COMMAND [ARG ...] starts `bash scripts/tool.sh host-stop-controller COMMAND` over the day inside
# guard.sh, with the day's stand-in first on PATH, and keeps its output, error and exit under DAY/out.
ctl() {
  local day=$work/days/$1 command=$2 n tag words
  shift 2
  mkdir -p "$day/out"
  n=$(find "$day/out" -name '*.exit' | wc -l)
  tag=$(printf '%02d-%s' "$n" "$command")
  case $command in
  run) words=(run --operator "$day/operator.json" --package "$day/package.json" --evidence "$day/evidence") ;;
  *) words=("$command" --operator "$day/operator.json" --evidence "$day/evidence") ;;
  esac
  (cd "$tree" && PATH="$day/bin:$PATH" "$here/guard.sh" bash scripts/tool.sh host-stop-controller "${words[@]}" "$@") \
    >"$day/out/$tag.out" 2>"$day/out/$tag.err"
  printf '%s\n' "$?" >"$day/out/$tag.exit"
}

# norm replaces each day's path with DAY, each SHA-256 with SHA256 and each POSIX time with TIME.
norm() {
  sed -E -e "s#$work/days/[^/ ':]*#DAY#g" -e 's/[0-9a-f]{64}/SHA256/g' -e 's/[0-9]{10}(\.[0-9]+)?/TIME/g'
}

# said NAME prints the exit and the lines of the day's last command, the guard's own line left out.
said() {
  local base
  base=$(find "$work/days/$1/out" -name '*.exit' | sort | tail -1)
  base=${base%.exit}
  printf 'exit %s: %s\n' "$(cat "$base.exit")" \
    "$(grep -v '^guard: network namespace' "$base.err" | cat "$base.out" - | paste -s -d'|' | sed 's/|/ | /g')" | norm
}

marks() { find "$work/days/$1/evidence/injection" -type f -printf '%f\n' 2>/dev/null | sort | paste -s -d' '; }

target() { if [ -e "$work/days/$1/plane/stopped" ]; then echo stopped; else echo running; fi; }

# start NAME starts the target on the stand-in: its record then reads `running` with its launch at this second.
start() {
  date -u '+%Y-%m-%dT%H:%M:%S+00:00' >"$work/days/$1/plane/launched"
  rm -f "$work/days/$1/plane/stopped"
}

# hit NAME SIGNAL starts `run`, waits for the call that plane/knob-slow holds, and sends SIGNAL to the
# controller's process, which it finds by the day's path in the command line.
hit() {
  local name=$1 signal=$2 pid p
  ctl "$name" run 2>/dev/null &
  local job=$!
  for _ in $(seq 1 300); do
    [ -e "$work/days/$name/plane/slow" ] && break
    sleep 0.1
  done
  sleep 0.3
  pid=
  for p in $(pgrep -x kestrike-tools); do
    if tr '\0' ' ' <"/proc/$p/cmdline" | grep -q -- "$work/days/$name/"; then pid=$p; fi
  done
  printf 'marks at the signal: %s\n' "$(marks "$name")"
  [ -n "$pid" ] && kill "-$signal" "$pid"
  wait "$job" 2>/dev/null
}

# judge NAME TAG starts `bash scripts/tool.sh gameday-judge` over the day's evidence and prints its exit with
# the record's status, verdict and result, or its refusal.
judge() {
  local day=$work/days/$1 tag=$2 code=0
  (cd "$tree" && "$here/guard.sh" bash scripts/tool.sh gameday-judge --evidence "$day/evidence" --record "$day/record-$tag.json") \
    >"$day/out/judge-$tag.out" 2>"$day/out/judge-$tag.err" || code=$?
  if [ -e "$day/record-$tag.json" ]; then
    printf 'exit %s: %s\n' "$code" "$(jq -r '[.run_status, .verdict, .result] | join(", ")' "$day/record-$tag.json")"
  else
    printf 'exit %s: %s\n' "$code" "$(grep -v '^guard: network namespace' "$day/out/judge-$tag.err" | paste -s -d' ')" | norm
  fi
}

until_second() {
  local left=$(($1 - $(date +%s)))
  if [ "$left" -gt 0 ]; then sleep "$left"; fi
}

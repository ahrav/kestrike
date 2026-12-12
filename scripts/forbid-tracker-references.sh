#!/usr/bin/env bash
# Usage:
#   forbid-tracker-references.sh            scan tracked text outside frozen paths
#   forbid-tracker-references.sh --staged   scan lines added by the staged diff
#
# The check reports tracker and code-review references:
#   - `#` followed by a number;
#   - a number behind issue, pull request, PR, ticket or merge request;
#   - `owner/repo#N`;
#   - a GitHub issue or pull request URL;
#   - a member or field named issue or pull_request that holds a number;
#   - `blotter` followed by issue, pull request or PR.
# A reference split over two lines is reported at its second line.
#
# These `#` numbers pass: an AArch64 immediate operand, `Report #1`, a stack
# frame or fuzzer log line (`#0 std::...`, `#2 NEW`), `PKCS #8`, a numeric
# character reference (`&#38;`), its tail (`#91;`), an address (`#10.0.1.5`),
# a kernel build count (`#1 SMP`), a sequence element (`element #0`), a barrier
# option (`DMB #0`), a checker's pass count (`PASS #0`), a six-digit colour in
# an SVG file and the recorded disassembly of `@listings`.
#
# The matcher skips each path that `frozen_paths` of chaos/project.yaml lists
# and each other pattern in `@frozen`, and passes the `issue` member in paths
# matching `@known`.
#
# Exit 1 on a match, 2 on a tool failure.
set -euo pipefail

report_tool_failure() {
  echo "forbid-tracker-references: $1 failed with exit $2" >&2
  exit 2
}

# The matcher reads `git grep -z -n` output, or with `--diff` the output of
# `git diff -U0 --no-prefix --output-indicator-new='>'`, prints the path, the
# line number and the matched fragments of each matching line, and exits 1 if
# it reports any match.
read -r -d '' MATCHER <<'PERL' || true
use strict;
use warnings;

# Paths that stand as the chaos contract holds them: the entries of
# `frozen_paths`, which the caller passes in FROZEN_PATHS one a line, and the
# records a chaos receipt binds by digest.
my @frozen = map { my $path = quotemeta($_); $path =~ m{/\z} ? qr{\A$path} : qr{\A$path\z} }
  grep { length } split /\n/, ($ENV{FROZEN_PATHS} // "");
push @frozen, (
  qr{\Achaos/READINESS\.md\z}, qr{\Achaos/ledger\.json\z}, qr{\Achaos/receipts/},
  qr{\Achaos/runs/}, qr{\Achaos/tests/},
  qr{\Acrates/kestrike-tools/tests/chaos_recorded/},
  qr{\Acrates/kestrike-tools/tests/chaos_contract_streams/},
  qr{\Acrates/campaign-supervisor/src/campaign/known_tests\.rs\z},
);

# The campaign supervisor's known-findings rows hold an `issue` number that a
# frozen chaos judge reads from the sweep status.
my @known = (
  qr{\Acrates/campaign-supervisor/src/campaign/(?:known|seeds)(?:_tests)?\.rs\z},
  qr{\Acrates/campaign-supervisor/README\.md\z},
);

# `$edge` stands where a word starts: at a word boundary or behind an escaped tab or line feed.
my $edge = qr/(?:\b|(?<=\\[tn]))/;
# Recorded disassembly, whose operands and branch targets hold `#` before a number.
my @listings = (
  qr{\Acrates/kestrike-tools/(?:src|tests)/scan_tag_compare/\w+_recorded\.json\z},
);

my $operand = qr/(?:${edge}[xwvqdsbhr]\d{1,2}(?:\.\d{1,2}[bhsdq])?|${edge}(?:sp|xzr|wzr|lr)|\{\w+(?::v)?\}(?:\.\d+[bhsdq])?|\]|\#\d+)/;

sub allowed_token {
  my ($before, $after) = @_;
  return 1 if $before =~ /${operand}\s*,\s*\z/;
  return 1 if $before =~ /\b(?:lsl|lsr|asr|ror|msl|svc|brk|hvc|smc)\s+\z/i;
  return 1 if $before =~ /\bReports?\s+(?:\#\d+\s+(?:and|or)\s+)?\z/;
  return 1 if $before =~ /\bPKCS\s+\z/;
  return 1 if $before =~ /\belement\s+\z/ || $after =~ /\A\s+SMP\b/;
  return 1 if $before =~ /${edge}(?:DMB|DSB|ISB|PASS|FAIL)\s+\z/;
  return 1 if $before =~ /(?:\A|["'`])\s*\z/
    && $after =~ /\A\s+(?:0x[0-9a-f]+\s+in\s+)?(?:\{closure|[A-Za-z_]\w*(?:::|_)|(?:NEW|REDUCE|INITED|pulse|DONE)\b)/;
  return 0;
}

sub references {
  my ($path, $text) = @_;
  my @found;
  while ($text =~ /(?<![\w&\$#\/])(?<!&amp;)\#\d+(?![\w;])(?!\.\d)/g) {
    my ($start, $end) = ($-[0], $+[0]);
    next if $path =~ /\.svg\z/ && $end - $start == 7;
    next if grep { $path =~ $_ } @listings;
    my $from = $start > 80 ? $start - 80 : 0;
    push @found, substr($text, $start, $end - $start)
      unless allowed_token(substr($text, $from, $start - $from), substr($text, $end, 80));
  }
  push @found, $1 while $text =~ /(\b(?:issues?|pull[ -]?requests?|PRs?|tickets?|merge requests?)\s+\#?\d+\b)/gi;
  push @found, $1 while $text =~ /(\bblotter\s+(?:issues?|pull[ -]?requests?|PRs?)\b)/gi;
  push @found, $1 while $text =~ /((?<![\w\/.-])[\w.-]+\/[\w.-]+\#\d+\b(?!\.\d))/g;
  push @found, $1 while $text =~ /(github\.com\/[\w.-]+\/[\w.-]+\/(?:issues|pulls?)\/\d+)/gi;
  if (!grep { $path =~ $_ } @known) {
    push @found, $1 while $text =~ /(\b(?:issue|pull_request)s?\\*"?\s*[:=]\s*\\*"?\#?\d+)/gi;
  }
  return @found;
}

my $status = 0;
my ($last_path, $last_line, $last_tail) = ("", 0, "");
sub judge {
  my ($path, $line, $text) = @_;
  return if grep { $path =~ $_ } @frozen;
  my @found = references($path, $text);
  # A reference split over two lines: the word ends one line and the number starts the next.
  if ($path eq $last_path && $line == $last_line + 1 && $last_tail ne ""
      && $text =~ /\A[\s\/!*#]*((?:requests?\s+)?\#?\d+)\b/) {
    push @found, "$last_tail $1";
  }
  ($last_path, $last_line) = ($path, $line);
  $last_tail = $text =~ /\b((?:issues?|pull[ -]?requests?|pull|PRs?|tickets?|merge requests?))[\s\\]*\z/i ? $1 : "";
  return unless @found;
  $status = 1;
  print "$path:$line: ", join(", ", @found), "\n";
}

if (@ARGV && $ARGV[0] eq "--diff") {
  my ($path, $line) = ("", 0);
  while (my $row = <STDIN>) {
    chomp $row;
    if ($row =~ /\A\+\+\+ (.*?)\t?\z/) { $path = $1; next; }
    if ($row =~ /\A@@ [^+]*\+(\d+)/) { $line = $1; next; }
    if ($row =~ /\A>(.*)\z/s) { judge($path, $line, $1); $line++; }
  }
} else {
  while (my $row = <STDIN>) {
    chomp $row;
    my ($path, $line, $text) = split /\0/, $row, 3;
    judge($path, $line, $text) if defined $text;
  }
}
exit $status;
PERL

finish() {
  if [ "$1" -eq 1 ]; then
    echo "tracker references found; state what the code, document or record holds instead." >&2
    exit 1
  fi
  if [ "$1" -ne 0 ]; then
    report_tool_failure "perl" "$1"
  fi
  exit 0
}

status=0
top=$(git rev-parse --show-toplevel) || status=$?
if [ "$status" -ne 0 ]; then
  report_tool_failure "git rev-parse" "$status"
fi
# The entries of `frozen_paths` in the checkout's chaos/project.yaml, one a line.
FROZEN_PATHS=$(awk '
  /^frozen_paths:/ { listed = 1; next }
  listed && /^[ \t]+- / { sub(/^[ \t]+- /, ""); sub(/[ \t]+$/, ""); print; next }
  listed { listed = 0 }
' "$top/chaos/project.yaml" 2>/dev/null) || FROZEN_PATHS=""
export FROZEN_PATHS

if [ "${1:-}" = "--staged" ]; then
  # `>` marks added lines, including those whose content starts with `+`.
  # `--no-prefix` gives the matcher repository-relative paths; the `@@`
  # header supplies the first new-side line number.
  status=0
  diff=$(git diff --cached --text --no-ext-diff --no-textconv -U0 --no-color --no-prefix --output-indicator-new='>') || status=$?
  if [ "$status" -ne 0 ]; then
    report_tool_failure "git diff" "$status"
  fi
  status=0
  printf '%s\n' "$diff" | perl -e "$MATCHER" -- --diff || status=$?
  finish "$status"
fi

# `git grep` exits 1 when it selects no candidate line.
listing=$(mktemp "${TMPDIR:-/tmp}/tracker-references.XXXXXX")
trap 'rm -f "$listing"' EXIT
status=0
git -C "$top" grep -z -n -I -P -e '#[0-9]|(?i:issue|pull|\bprs?\b|ticket|merge request|blotter)|github\.com|^[\s/!*#]*(?i:requests?\s+)?#?[0-9]' -- ':/' > "$listing" || status=$?
if [ "$status" -gt 1 ]; then
  report_tool_failure "git grep" "$status"
fi
status=0
perl -e "$MATCHER" < "$listing" || status=$?
finish "$status"

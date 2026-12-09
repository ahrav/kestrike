#!/usr/bin/env python3
"""Validate the frozen schedule and report loss-positive block contrasts."""
import csv
import math
import random
import re
import statistics as stats
import sys
from pathlib import Path

from guard import load, receipt, require
from issuer import SENTENCE

BLOCKED = ('The release comparison of acknowledged fill and verified hit after checkpoint publication with the '
           'mutation log open is blocked, not measured: the release driver cannot write and verify the staged '
           'checkpoint units through the public interface, and opening the log over a record that names an '
           'unwritten checkpoint does not measure that state.')
ARMS = ('unlogged', 'log-open')
PHASES = ('fill', 'hit')
METRICS = ('ops_s', 'bytes_s', 'p50_ns', 'p90_ns', 'p99_ns')
FIELDS = ('ops', 'bytes', 'ns', *METRICS, 'instructions')
KEYS, BYTES_PER_ROUND = 256, 39_303_680
T95_47 = 2.0117405137297655


def schedule():
    block = 0
    for phase, count, seed, other in (('null', 3, 9370, 'B2'), ('pair', 2, 9371, 'A'), ('confirm', 2, 9372, 'A')):
        rng = random.Random(seed)
        for index in range(1, count + 1):
            labels = ('B1', other) if rng.randrange(2) == 0 else (other, 'B1')
            for arm in ARMS:
                block += 1
                yield (f'{block:02d}', phase, str(index), arm, str(seed), labels * 12)


def schedule_text():
    return ''.join('\t'.join((*row[:5], ' '.join(row[5]))) + '\n' for row in schedule())


def gate_passed(gate):
    """Register, Acquire and Extended Report each reached a successful terminal ahead of the medium's admission."""
    require(type(gate) is list and all(type(line) is str for line in gate), 'gate record shape')
    return (all(any(line.startswith(f'{name} Success ') for line in gate)
                for name in ('Register', 'Acquire', 'Extended Report')) and
            any(line.startswith('admitted ') for line in gate))


def assignment_digest(path):
    """The digest the issuer printed for the one assignment it wrote into the state directory."""
    evidence = next(parent for parent in path.resolve().parents if (parent / 'binding.json').is_file())
    lines = [line for line in (evidence / 'issuer.log').read_text().splitlines() if line.startswith('issued ')]
    require(len(lines) == 1, 'issuer log must hold one issued assignment')
    match = re.search(r' assignment_sha256=([0-9a-f]{64})$', lines[0])
    require(match, 'issuer log holds no assignment digest')
    return match[1]


def summary(result):
    """One line of what a smoke run shows: the gate, the fresh format, the counts and the store calls."""
    gate = '; '.join(result['gate'])
    return (f"end={result['end']} arm={result['arm']} format_id={result['format_id']} roots_before_format="
            f"{result['roots_before_format']} zero_writes={result['zero_writes']} session={result['session']} "
            f"gate=[{gate}] acknowledged_fills={result['warm']['fill']['ops'] + result['timed']['fill']['ops']} "
            f"verified_hits={result['warm']['hit']['ops'] + result['timed']['hit']['ops']} "
            f"store_calls_warm={result['store_calls_warm']} store_calls_timed={result['store_calls_timed']} "
            f"log_blocks={result['log_blocks']} published_checkpoint={result['published_checkpoint']}")


def classify_run(path, bound, label, arm, rounds, core):
    result = load(path)
    for field in ('bdf', 'volume', 'boot'):
        require(result[field] == bound[field], f'{path}: changed {field}')
    require((result['end'], result['arm'], result['rounds'], result['seed'], result['cpu']) ==
            (label, arm, rounds, 937, core), f'{path}: run differs from schedule')
    require(result['roots_before_format'] == 'Unformatted' and result['zero_writes'] == 8 and
            re.fullmatch(r'[0-9a-f]{32}', result['format_id']) and int(result['format_id'], 16) != 0 and
            gate_passed(result['gate']), f'{path}: incomplete attach evidence')
    require(result['assignment_sha256'] == assignment_digest(path), f'{path}: another assignment')
    require(result['log_open'] is (arm == 'log-open') and result['published_checkpoint'] is False and
            result['blocked'] == BLOCKED and type(result['log_blocks']) is int and
            (result['log_blocks'] > 0 if arm == 'log-open' else result['log_blocks'] == 0), f'{path}: wrong arm')
    require(result['store_calls_warm'] == result['store_calls_timed'] == 0, f'{path}: store touched')
    for stage, count in (('warm', 50), ('timed', rounds)):
        for phase in PHASES:
            row = result[stage][phase]
            require(row['ops'] == count * KEYS and row['bytes'] == count * BYTES_PER_ROUND,
                    f'{path}: incomplete {stage} {phase}')
            require(all(type(row[key]) in (float, int) and math.isfinite(row[key]) and row[key] > 0
                        for key in ('ns', *METRICS)), f'{path}: invalid figures')
            require(row['p50_ns'] <= row['p90_ns'] <= row['p99_ns'], f'{path}: percentile order')
            for unit in ('ops', 'bytes'):
                require(math.isclose(row[f'{unit}_s'], row[unit] * 1e9 / row['ns']), f'{path}: invalid rate')
            instructions = row['instructions']
            require(instructions is None or type(instructions) is int and instructions > 0,
                    f'{path}: invalid instruction count')
    return result


def attempt(root, bound, block, arm, labels, number):
    directory = root / 'blocks' / f'{block}-{arm}-{number}'
    if not directory.exists():
        return 'missing', []
    status = (directory / 'status').read_text().strip() if (directory / 'status').exists() else 'incomplete'
    require(status in ('failed', 'success', 'incomplete'), f'{directory}: invalid status')
    lines = (directory / 'block.log').read_text().splitlines()
    expected = f"block={block} arm={arm} order={' '.join(labels)}"
    require(lines and lines[0] == expected, f'{directory}: invalid order record')
    if status == 'success':
        require(len(lines) > 1 and (match := re.search(r' load1=([0-9]+\.[0-9]+) ', lines[1]))
                and float(match[1]) <= 1.00, f'{directory}: missing eligible load reading')
    rows = []
    for pos, label in enumerate(labels, 1):
        base = directory / f'{pos:02d}-{label}'
        path = base.with_suffix('.json')
        marker = base.with_suffix('.exit')
        if marker.exists():
            rc = int(marker.read_text())
            row = None
            if rc == 0:
                try:
                    row = classify_run(path, bound, label, arm, 1200, int((root / 'cpu.txt').read_text()))
                except (OSError, ValueError, KeyError, TypeError):
                    if status == 'success':
                        raise
            rows.append((pos, label, rc, row, path))
    if status == 'success':
        require(len(rows) == 24 and all(row[3] for row in rows), f'{directory}: incomplete successful attempt')
    return status, rows


def readings(blocks, arm, phase, field):
    result = {'null': [], 'pair': [], 'confirm': []}
    samples, reference = [], []
    sign = -1 if field.endswith('_s') else 1
    for kind, mode, rows in blocks:
        if mode != arm:
            continue
        x = [row['timed'][phase][field] for row in rows if row['end'] == 'B1']
        y = [row['timed'][phase][field] for row in rows if row['end'] != 'B1']
        require(len(x) == len(y) == 12, 'unbalanced block')
        contrast = 100 * sign * (stats.mean(y) - stats.mean(x)) / stats.mean(x)
        result[kind].append(contrast)
        if kind != 'null':
            reference.extend(x)
            samples.extend(sign * (a - b) for a, b in zip(y, x))
    null = max(map(abs, result['null']))
    pair_mean = stats.mean(result['pair'])
    confirmed = pair_mean > null and all(value > null for value in result['confirm'])
    require(len(samples) == 48, 'interval requires 48 paired observations')
    center = stats.mean(samples)
    width = T95_47 * stats.stdev(samples) / math.sqrt(len(samples))
    scale = 100 / stats.mean(reference)
    return result, null, pair_mean, confirmed, ((center - width) * scale, (center + width) * scale)


def flatten(result):
    if result is None:
        return [''] * (6 + 4 * len(FIELDS))
    main = [result[k] for k in ('format_id', 'session', 'lifetime', 'store_calls_warm', 'store_calls_timed', 'boot')]
    return main + [result[stage][phase][key] for stage in ('warm', 'timed') for phase in PHASES for key in FIELDS]


def analyze(root, bound, dest):
    require((root / 'schedule.tsv').read_text() == schedule_text(), 'schedule changed')
    dest.mkdir(parents=True, exist_ok=True)
    results = []
    ids, sessions = set(), set()
    columns = ('block', 'phase', 'arm', 'order_seed', 'attempt', 'status', 'slot', 'label', 'exit', 'raw',
               'format_id', 'session', 'lifetime', 'store_calls_warm', 'store_calls_timed', 'boot')
    metrics = [f'{stage}_{phase}_{field}' for stage in ('warm', 'timed') for phase in PHASES for field in FIELDS]
    complete = True
    with (dest / 'runs.tsv').open('x', newline='') as stream:
        table = csv.writer(stream, delimiter='\t', lineterminator='\n')
        table.writerow((*columns, *metrics))
        for block, phase, _, arm, seed, labels in schedule():
            accepted = None
            for number in (1, 2):
                status, rows = attempt(root, bound, block, arm, labels, number)
                require(not (accepted is not None and status != 'missing'), 'extra attempt after success')
                for pos, label, rc, row, path in rows:
                    table.writerow((block, phase, arm, seed, number, status, pos, label, rc, path, *flatten(row)))
                if status == 'success':
                    require(complete, 'later block ran after unresolved block')
                    require(number == 1 or previous == 'failed', 'retry without a failed first attempt')
                    accepted = []
                    for _, _, _, row, _ in rows:
                        require(row['format_id'] not in ids and row['session'] not in sessions,
                                'format or tenure reused')
                        ids.add(row['format_id'])
                        sessions.add(row['session'])
                        accepted.append(row)
                previous = status
            if accepted is None:
                complete = False
            else:
                results.append((phase, arm, accepted))
    with (dest / 'direct-1763-device.md').open('x') as report:
        write = lambda value='': print(value, file=report)
        write('# Release comparison on shared EBS\n')
        write(BLOCKED + '\n')
        if (root / 'issuer.log').is_file() and (root / 'smoke' / 'complete').is_file():
            write(SENTENCE + '\n')
        write('The driver’s persistent, host-local store stands in for the off-volume failover store.\n')
        write('Log-open is a diagnostic: its shard record names a checkpoint no device write backs. It has no published checkpoint.\n')
        ebs_type = (root / 'volume-type.txt').read_text().strip()
        require(ebs_type == 'io2', 'volume type evidence differs')
        write(f"Volume `{bound['volume']}`, `{ebs_type}`, {bound['size']} bytes, controller `{bound['bdf']}`, boot `{bound['boot']}`.")
        write(f"\nMappings SHA-256: `{bound['mappings_sha256']}`.\n")
        write('Host, boot conditions, bind output, source and executable digests are in the accompanying evidence.\n')
        if not complete or not (end := root / 'end.txt').is_file() or not end.read_text().startswith('complete '):
            write('**Invalid or incomplete record. The asking line stays held.**')
            return 2
        return verdict(write, results)


def verdict(write, blocks):
    clean = diagnostic_clean = True
    for arm in ARMS:
        write(f'## {arm}\n')
        write('| Row | Null blocks (%) | Resolution (%) | Pair blocks (%) | Pair mean (%) | Confirmation blocks (%) | 95% interval (%) | Confirmed slower |')
        write('|---|---:|---:|---:|---:|---:|---:|---|')
        for phase in PHASES:
            for field in METRICS:
                contrasts, null, pair_mean, slower, (lo, hi) = readings(blocks, arm, phase, field)
                parts = [' / '.join(f'{v:+.4f}' for v in contrasts[k]) for k in ('null', 'pair', 'confirm')]
                write(f'| {phase} {field} | {parts[0]} | {null:.4f} | {parts[1]} | {pair_mean:+.4f} | '
                      f'{parts[2]} | [{lo:+.4f}, {hi:+.4f}] | {slower} |')
                if arm == 'unlogged':
                    clean &= not slower and lo <= 0
                else:
                    diagnostic_clean &= not slower
        write()
        for phase in PHASES:
            for label in ('B1', 'B2', 'A'):
                rows = [row['timed'][phase] for _, mode, block in blocks if mode == arm
                        for row in block if row['end'] == label]
                counts = [row['instructions'] / row['ops'] for row in rows if row['instructions'] is not None]
                average = f'{stats.mean(counts):.2f}' if counts else 'unavailable'
                write(f'{phase} {label}: mean user instructions/operation {average}; {len(counts)} of {len(rows)} whole counter runs.')
        write()
    write('Each row’s resolution is the largest absolute null-block contrast, beside the earlier record’s unreached 0.0125% target.')
    write('Intervals use 48 adjacent A/B differences across the pair and confirmation blocks and a two-sided Student t interval. '
          'They do not adjust for serial dependence or the number of rows. The null, pair and confirmation blocks stay separate.')
    write(f'\nUnlogged clean: **{clean}**. Log-open diagnostic has no confirmed slower row: **{diagnostic_clean}**.')
    write('The cell pair is a separate fact. The lead must read it alongside this record before acting on the asking line.')
    return 0 if clean and diagnostic_clean else 1


def main():
    mode, evidence, bdf, volume, *rest = sys.argv[1:]
    root = Path(evidence)
    bound = receipt(root, bdf, volume)
    if mode == 'check' and len(rest) == 5:
        path, label, arm, rounds, core = rest
        print(summary(classify_run(Path(path), bound, label, arm, int(rounds), int(core))))
    elif mode == 'schedule' and not rest:
        print(schedule_text(), end='')
    elif mode == 'block' and len(rest) == 3:
        block, arm, order = rest
        require((root / 'schedule.tsv').read_text() == schedule_text(), 'schedule changed')
        require(any(row[0] == block and row[3] == arm and row[5] == tuple(order.split()) for row in schedule()),
                'block differs from schedule')
    elif mode == 'report' and len(rest) == 1:
        return analyze(root, bound, Path(rest[0]))
    else:
        raise ValueError('unknown analysis invocation')
    return 0


if __name__ == '__main__':
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, TypeError) as error:
        sys.exit(f'comparison evidence: {error}')

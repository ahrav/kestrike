#!/usr/bin/env python3
"""Identify the comparison controller from independent live host observations."""
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys

BDF = re.compile(r"[0-9a-f]{4}:[0-9a-f]{2}:[0-9a-f]{2}\.[0-7]\Z")
VOLUME = re.compile(r"vol-(?:[0-9a-f]{8}|[0-9a-f]{17})\Z")
BOOT = Path('/proc/sys/kernel/random/boot_id')


def require(condition, message):
    if not condition:
        raise ValueError(message)


def unique(pairs):
    fields = dict(pairs)
    require(len(fields) == len(pairs), 'duplicate field')
    return fields


def load(path):
    return json.loads(path.read_text(), object_pairs_hook=unique)


def sha(path):
    with path.open('rb') as stream:
        digest = hashlib.sha256()
        for block in iter(lambda: stream.read(1 << 20), b''):
            digest.update(block)
        return digest.hexdigest()


def requested(bdf, volume):
    require(BDF.fullmatch(bdf) and VOLUME.fullmatch(volume), 'invalid controller address or volume ID')


def ancestry(path, visited):
    device = path.resolve(strict=True)
    require(device not in visited, 'block ancestry repeats')
    visited = visited | {device}
    if (device / 'partition').is_file():
        return ancestry(device.parent, visited)
    children = list((device / 'slaves').iterdir())
    if children:
        return set().union(*(ancestry(child, visited) for child in children))
    devices = {name for name in device.parts if BDF.fullmatch(name)}
    require(devices, f'cannot prove PCI backing for {device}')
    return devices


def boot_devices():
    devices = set()
    for path in ('/', '/boot', '/boot/efi'):
        if not Path(path).is_dir():
            continue
        number = subprocess.check_output(['findmnt', '-nro', 'MAJ:MIN', '-T', path], text=True).strip()
        require(re.fullmatch(r'[0-9]+:[0-9]+', number), f'cannot identify {path} block device')
        devices.update(ancestry(Path('/sys/dev/block') / number, set()))
    return sorted(devices)


def pci(bdf, driver):
    device = Path('/sys/bus/pci/devices') / bdf
    require((device / 'driver').resolve(strict=True).name == driver, f'{bdf} is not on {driver}')


def before(bdf, volume, controller):
    require(re.fullmatch(r'nvme[0-9]+', controller), 'invalid NVMe controller name')
    entry = Path('/sys/class/nvme') / controller
    require((entry / 'serial').read_text().strip() == volume.replace('-', ''), 'controller serial differs')
    require((entry / 'device').resolve(strict=True).name == bdf, 'controller address differs')
    require((entry / 'model').read_text().strip() == 'Amazon Elastic Block Store', 'controller is not EBS')
    namespace = [path.name for path in entry.iterdir() if re.fullmatch(controller + r'n[0-9]+', path.name)]
    require(len(namespace) == 1, 'controller must have exactly one namespace')
    pci(bdf, 'nvme')
    return {'controller': controller, 'namespace': namespace[0]}


def read_mappings(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    with os.fdopen(fd, 'rb') as stream:
        require(stat.S_ISREG(os.fstat(stream.fileno()).st_mode), 'mappings must be a regular file')
        data = stream.read((1 << 20) + 1)
    require(0 < len(data) <= 1 << 20 and data.endswith(b'\n'), 'invalid mappings length or termination')
    return unique([line.split('=', 1) for line in data.decode().splitlines()]), hashlib.sha256(data).hexdigest()


def receipt(evidence, bdf, volume):
    requested(bdf, volume)
    bound = load(evidence / 'binding.json')
    require(bound['bdf'] == bdf and bound['volume'] == volume, 'binding differs from requested controller')
    require(bound['boot_devices'] and bdf not in bound['boot_devices'], 'binding is for a boot device')
    require(bound['kind'] == 'ebs', 'binding is not shared EBS')
    fields, digest = read_mappings(evidence / 'mappings')
    require((fields['nvme.bdf'], fields['nvme.volume'], fields['nvme.kind'], fields['boot']) ==
            (bdf, volume, 'ebs', bound['boot']), 'receipt and mappings name different attachments')
    require(digest == bound['mappings_sha256'], 'recorded mappings digest changed')
    return bound


def live(evidence, bdf, volume, state):
    bound = receipt(evidence, bdf, volume)
    require(BOOT.read_text().strip() == bound['boot'], 'boot changed')
    require(boot_devices() == bound['boot_devices'], 'boot device set changed')
    require(Path(bound['state']) == state.resolve(strict=True), 'state directory differs')
    pci(bdf, 'vfio-pci')
    _, digest = read_mappings(state / 'mappings')
    require(digest == bound['mappings_sha256'], 'live mappings digest changed')
    return bound


def run():
    mode, bdf, volume, state, evidence, *rest = sys.argv[1:]
    requested(bdf, volume)
    state, evidence = Path(state), Path(evidence)
    if mode == 'live' and not rest:
        live(evidence, bdf, volume, state)
        return
    require(bdf not in (boots := boot_devices()), 'refusing a boot controller')
    boot = BOOT.read_text().strip()
    if mode == 'before' and len(rest) == 1:
        record = before(bdf, volume, rest[0])
        record.update(bdf=bdf, volume=volume, boot=boot, boot_devices=boots)
        print(json.dumps(record, sort_keys=True))
    elif mode == 'bound' and not rest:
        record = load(evidence / 'before.json')
        require((record['bdf'], record['volume'], record['boot'], record['boot_devices']) ==
                (bdf, volume, boot, boots), 'prebind evidence differs')
        pci(bdf, 'vfio-pci')
        path = evidence / 'mappings'
        fields, digest = read_mappings(path)
        require((fields['nvme.bdf'], fields['nvme.volume'], fields['nvme.serial'], fields['nvme.kind'], fields['boot']) ==
                (bdf, volume, volume.replace('-', ''), 'ebs', boot), 'bind mapped another target')
        require(int(fields['nvme.capacity']) >= 4 << 30, 'bound volume is smaller than 4 GiB')
        require(not any(field.startswith('eni.') for field in fields), 'binding includes an ENI')
        record.update(kind='ebs', size=int(fields['nvme.capacity']), state=os.fspath(state.resolve(strict=True)),
                      mappings_sha256=digest)
        print(json.dumps(record, sort_keys=True))
    else:
        raise ValueError('unknown guard invocation')


if __name__ == '__main__':
    try:
        run()
    except (OSError, ValueError, KeyError, subprocess.CalledProcessError) as error:
        sys.exit(f'device admission: {error}')

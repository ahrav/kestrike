#!/usr/bin/env python3
"""Issue a format assignment for the operator's one admitted shared EBS attachment."""
import hashlib
import hmac
import os
from pathlib import Path
import re
import struct
import sys
from urllib.error import URLError
from urllib.request import HTTPRedirectHandler, ProxyHandler, Request, build_opener

from guard import live, read_mappings, require

SENTENCE = ("The campaign's operator issued the volume's attachment assignment with a signer outside the product, "
            "in the product's schema, in the place of the control plane's issuer; the release attach verified it.")


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args):
        return None


def current_metadata():
    opener = build_opener(ProxyHandler({}), NoRedirect())
    base = 'http://169.254.169.254/latest'

    def read(path, headers, method):
        with opener.open(Request(base + path, headers=headers, method=method), timeout=5) as reply:
            data = reply.read(4097)
        require(0 < len(data) <= 4096, 'metadata response length')
        return data.decode('ascii').strip()

    token = read('/api/token', {'X-aws-ec2-metadata-token-ttl-seconds': '60'}, 'PUT')
    headers = {'X-aws-ec2-metadata-token': token}
    return (read('/meta-data/instance-id', headers, 'GET'),
            read('/meta-data/placement/availability-zone', headers, 'GET'))


def assignment(secret, fields, identifier):
    def text(value):
        require(re.fullmatch(r'[a-zA-Z0-9_:.\-/]{1,63}', value), 'invalid assignment identifier field')
        return value.encode('ascii').ljust(64, b'\0')

    require(len(fields) == 9 and len(identifier) == 16 and any(identifier), 'assignment shape')
    body = (struct.pack('<I', 3) + b''.join(map(text, fields)) + identifier +
            struct.pack('<QQQIBB', 1, 1, 0, 1, 1, 1))
    return body + hmac.digest(secret, b'ebs-assignment01' + body, 'sha256')


def create(path, data):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o600)
    with os.fdopen(fd, 'wb') as file:
        file.write(data)
        file.flush()
        os.fsync(file.fileno())


def run():
    state, evidence = Path(os.environ['STATE']), Path(os.environ['EVIDENCE'])
    bdf, volume = os.environ['BDF'], os.environ['VOLUME']
    require(sys.argv[1:] == ['delete-on-termination=false'], 'operator must attest the attachment deletion flag')
    require(os.geteuid() == 0 and state.stat().st_mode & 0o777 == 0o700 and state.stat().st_uid == 0,
            'issuer needs the private root-owned state directory')
    bound = live(evidence, bdf, volume, state)
    fields, _ = read_mappings(state / 'mappings')
    instance, zone = current_metadata()
    require(instance == fields['instance'], 'IMDS instance differs from the bound instance')
    attachment = f"{bound['boot']}-{bdf}-{int(fields['nvme.nsid'])}"
    names = ['campaign-operator', instance, volume, zone, '1', '1', 'direct', 'comparison', attachment]
    secret = os.urandom(32)
    record = assignment(secret, names, os.urandom(16))
    for name in ('host.key', 'assignment', 'authority'):
        require(not os.path.lexists(state / name), f'{name} already exists; keep the existing attachment in custody')
    create(state / 'host.key', secret)
    create(state / 'assignment', record)
    fd = os.open(state, os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)
    print(f'issued attachment={attachment} incarnation=1 assignment_sha256={hashlib.sha256(record).hexdigest()}')


if __name__ == '__main__':
    try:
        run()
    except (OSError, ValueError, KeyError, URLError) as error:
        sys.exit(f'issuer: {error}')

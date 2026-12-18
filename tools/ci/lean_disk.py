"""Conversion evidence for os-dev-disk-lean-x86_64 only.

Offline: python3 -I tools/ci/lean_disk.py verify OUT IMAGE_DIGEST RECEIPT_SHA256
Requires Python 3.11+ for hashlib.file_digest. Use a stable, read-only copy
of the complete output at a canonical path without symlinks or .. components.
Use the sha256: OCI manifest digest and bare receipt hash pinned by an independent
reader of authenticated producer records. Check original execution, source tree,
dependency and output identities, success and custody separately. Cache hits
inherit the original execution. Equality cannot establish boot history.
"""
import argparse
import hashlib
import os
from pathlib import Path
import re
import subprocess
import tempfile


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def regular(path):
    require(path.is_file() and path.resolve() == path.absolute() and path.stat().st_size,
            f'expected nonempty regular file: {path}')
    return path


def metadata(path, size):
    require(regular(path).stat().st_size == size, f'wrong metadata size: {path}')
    with path.open('rb') as stream:
        data = stream.read(size + 1)
    require(len(data) == size, f'metadata changed: {path}')
    return data


def check_directory(path, names):
    require(path.resolve() == path.absolute() and path.is_dir(), f'invalid directory: {path}')
    remaining = set(names)
    for entry in path.iterdir():
        require(entry.name in remaining, f'unexpected entry: {entry}')
        remaining.remove(entry.name)
    require(not remaining, f'missing entries in {path}: {sorted(remaining)}')


def inventory(root, *, converted):
    names = {'disk', 'install.log'}
    if converted:
        names.add('conversion.sha256')
    check_directory(root, names)
    check_directory(root / 'disk', {'disk.qcow2', 'image-digest', 'revision'})
    # The producer copies its timestamped diagnostics. They are not proof of conversion.
    regular(root / 'install.log')


def sha256(path):
    with regular(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def receipt(root, image):
    disk = root / 'disk'
    require(re.fullmatch(r'sha256:[0-9a-f]{64}', image), 'invalid OCI digest')
    require(metadata(disk / 'image-digest', 72) == (image + '\n').encode(),
            'wrong image digest')
    require(metadata(disk / 'revision', 17) == b'development-loop\n',
            'wrong disk revision')
    digest = sha256(disk / 'disk.qcow2')
    return f'os-dev-disk-lean-x86_64 v1 {image} sha256:{digest}\n'.encode()


def build(base, output, compiled):
    require(os.environ.get('TILO_DEV_LOOP') == '1', 'requires development loop')
    # os-image.sh assembles dev-layout in TMPDIR. os-dev-disk.sh checks the
    # loaded manifest against it and moves the conversion into our private stage.
    with tempfile.TemporaryDirectory(dir=os.environ.get('TMPDIR') or '/tmp') as tmp:
        stage = Path(tmp) / 'factory'
        subprocess.run(['bash', 'tools/ci/publish/os-image.sh', 'dev-disk', 'x86_64',
                        base, stage, compiled], env=dict(os.environ, TMPDIR=tmp), check=True)
        layout = Path(tmp) / 'dev-layout'
        inventory(stage, converted=False)
        raw = metadata(layout / 'digest', 72)
        require(re.fullmatch(rb'sha256:[0-9a-f]{64}\n', raw), 'invalid layout digest')
        image = raw[:-1].decode('ascii')
        manifest = layout / 'oci' / 'blobs' / 'sha256' / image[7:]
        require(sha256(manifest) == image[7:],
                'wrong OCI manifest')
        require(metadata(layout / 'revision', 17) == b'development-loop\n',
                'wrong layout revision')
        record = receipt(stage, image)
        require(output.resolve() == output.absolute(), 'expected canonical output path')
        output.mkdir(parents=True, exist_ok=True)
        check_directory(output, set())
        subprocess.run(['mv', '--', stage / 'disk', stage / 'install.log', output], check=True)
        (output / 'conversion.sha256').write_bytes(record)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True, dest='command')
    producer = commands.add_parser('build')
    producer.add_argument('base')
    producer.add_argument('output', type=Path)
    producer.add_argument('compiled')
    verify = commands.add_parser('verify')
    verify.add_argument('output', type=Path)
    verify.add_argument('image')
    verify.add_argument('receipt_sha256')
    args = parser.parse_args()
    if args.command == 'build':
        build(args.base, args.output, args.compiled)
    else:
        inventory(args.output, converted=True)
        record = metadata(args.output / 'conversion.sha256', 171)
        require(hashlib.sha256(record).hexdigest() == args.receipt_sha256, 'wrong receipt pin')
        require(record == receipt(args.output, args.image), 'conversion mismatch')


if __name__ == '__main__':
    main()

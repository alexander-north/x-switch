"""Check release versions and assemble release assets; never publishes anything.

  python scripts/release.py                    check Cargo.toml and Cargo.lock agree
  python scripts/release.py --tag v0.1.7       ... and equal the tag
  python scripts/release.py --print-version    print the version
  python scripts/release.py --assemble --tag v0.1.7 --installer <exe> --signature <exe>.sig --output <dir>
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import tomllib

ROOT = Path(__file__).resolve().parent.parent
NAME = 'x-switch'
DOWNLOAD_URL = 'https://github.com/alexander-north/x-switch/releases/download'


def version(root=ROOT, tag=None):
    """Return the application version after checking both version files (and the tag) agree."""
    cargo = tomllib.loads((root / 'Cargo.toml').read_text(encoding='utf-8'))
    lock = tomllib.loads((root / 'Cargo.lock').read_text(encoding='utf-8'))
    if cargo['package']['name'] != NAME:
        raise ValueError(f'Cargo.toml package is not {NAME}')
    versions = [cargo['package']['version']]
    versions.extend(p['version'] for p in lock.get('package', []) if p['name'] == NAME)
    if len(versions) != 2 or len(set(versions)) != 1:
        raise ValueError(f'Versions in Cargo.toml and Cargo.lock disagree: {versions}')
    current = versions[0]
    if not re.fullmatch(r'\d+\.\d+\.\d+', current):
        raise ValueError(f'Release version must be major.minor.patch, got {current!r}')
    if tag is not None and tag != f'v{current}':
        raise ValueError(f'Expected tag v{current}, got {tag!r}')
    return current


def installer_name(current):
    return f'{NAME}_{current}_x64-setup.exe'


def sha256(path):
    with path.open('rb') as handle:
        return hashlib.file_digest(handle, 'sha256').hexdigest()


def write_text(path, text):
    path.write_text(text, encoding='utf-8', newline='\n')


def assemble(root, installer, signature, output, tag):
    """Copy the signed installer into an empty output directory with latest.json and SHA256SUMS.txt."""
    if tag is None:
        raise ValueError('Assembling release assets requires a tag')
    current = version(root, tag)
    expected = installer_name(current)
    if installer.name != expected or not installer.is_file():
        raise ValueError(f'Expected installer {expected}')
    with installer.open('rb') as handle:
        if handle.read(2) != b'MZ':
            raise ValueError('Installer is not a Windows executable')
    if signature.name != expected + '.sig' or not signature.is_file():
        raise ValueError(f'Expected signature {expected}.sig')
    # The feed carries the signature byte for byte, exactly as the signing tool wrote it.
    signature_text = signature.read_bytes().decode('utf-8')
    if not signature_text.strip():
        raise ValueError('Signature file is empty')
    notes = (root / 'docs/RELEASE_NOTES.md').read_text(encoding='utf-8')
    if not notes.strip():
        raise ValueError('docs/RELEASE_NOTES.md is empty')
    if output.exists() and (not output.is_dir() or any(output.iterdir())):
        raise ValueError('Output directory must be empty; refusing stale release assets')
    output.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(installer, output / expected)
    shutil.copyfile(signature, output / (expected + '.sig'))
    manifest = {
        'version': current,
        'notes': notes,
        'pub_date': datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace('+00:00', 'Z'),
        'url': f'{DOWNLOAD_URL}/{tag}/{expected}',
        'signature': signature_text,
    }
    write_text(output / 'latest.json', json.dumps(manifest, indent=2) + '\n')
    assets = sorted(p for p in output.iterdir() if p.is_file())
    write_text(output / 'SHA256SUMS.txt', ''.join(f'{sha256(p)}  {p.name}\n' for p in assets))
    return current


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument('--tag')
    parser.add_argument('--print-version', action='store_true')
    parser.add_argument('--assemble', action='store_true')
    parser.add_argument('--installer', type=Path)
    parser.add_argument('--signature', type=Path)
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    if args.print_version and args.assemble:
        parser.error('Use either --print-version or --assemble')
    packaging = [args.installer, args.signature, args.output]
    if args.assemble:
        if not all(packaging) or not args.tag:
            parser.error('--assemble requires --tag, --installer, --signature and --output')
    elif any(packaging):
        parser.error('--installer, --signature and --output require --assemble')
    current = version(tag=args.tag)
    if args.print_version:
        print(current)
        return
    if args.assemble:
        assemble(ROOT, args.installer, args.signature, args.output, args.tag)
        print(f'Release assets assembled for v{current} in {args.output}')
        return
    print(f'Release metadata verified: v{current}')


if __name__ == '__main__':
    main()

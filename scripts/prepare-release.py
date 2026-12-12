"""Stamp an immutable CI release commit and tag without changing main's development version.

CI orchestration only: it commits and pushes a tag. Do not run it as a local check.
"""
import argparse
from pathlib import Path
import re
import subprocess

ROOT = Path(__file__).resolve().parent.parent
VERSION_FILES = [
    ('Cargo.toml', r'(\[package\]\r?\nname = "x-switch"\r?\nversion = ")([^"]+)'),
    ('Cargo.lock', r'(\[\[package\]\]\r?\nname = "x-switch"\r?\nversion = ")([^"]+)'),
]


def read(path):
    # newline='' keeps the file's own line endings when it is written back.
    with path.open(encoding='utf-8', newline='') as handle:
        return handle.read()


def stamp(root, number):
    """Set both version files to <major>.<minor>.<number> and return the new version."""
    if not 1 <= number <= 65535:
        raise ValueError('Release run number must fit the Windows patch version (1–65535)')
    texts = {}
    for name, pattern in VERSION_FILES:
        text = read(root / name)
        matches = re.findall(pattern, text)
        if len(matches) != 1:
            raise ValueError(f'Expected one application version in {name}')
        texts[name] = text
    current = re.search(VERSION_FILES[0][1], texts['Cargo.toml'])[2]
    parts = re.fullmatch(r'(\d+)\.(\d+)\.\d+', current)
    if not parts:
        raise ValueError(f'Development version must be major.minor.patch, got {current!r}')
    version = f'{parts[1]}.{parts[2]}.{number}'
    # Validate everything before writing anything, so a failure leaves no half-stamped tree.
    for name, pattern in VERSION_FILES:
        text = re.sub(pattern, lambda m: m[1] + version, texts[name])
        with (root / name).open('w', encoding='utf-8', newline='') as handle:
            handle.write(text)
    return version


def check_existing_tag(root, tag, existing, stamped):
    """A retry may differ in commit time only. Compare raw headers even in shallow clones."""
    subprocess.run(['git', 'fetch', '--no-tags', '--depth=1', 'origin', f'refs/tags/{tag}'],
                   cwd=root, check=True)

    def identity(ref):
        data = subprocess.check_output(['git', 'cat-file', '-p', ref], cwd=root)
        headers = data.split(b'\n\n', 1)[0].splitlines()
        return [line for line in headers if line.startswith((b'tree ', b'parent '))]

    expected = identity(stamped)
    if len(expected) != 2 or identity(existing) != expected:
        raise ValueError(f'{tag} does not match the expected main parent and stamped tree')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('number', type=int)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    version = stamp(ROOT, args.number)
    subprocess.run(['git', 'add', 'Cargo.toml', 'Cargo.lock'], cwd=ROOT, check=True)
    subprocess.run(['git', '-c', 'user.name=github-actions[bot]', '-c',
                    'user.email=41898282+github-actions[bot]@users.noreply.github.com',
                    'commit', '-m', f'Release x-switch {version}'], cwd=ROOT, check=True)
    sha = subprocess.check_output(['git', 'rev-parse', 'HEAD'], cwd=ROOT, text=True).strip()
    # A run retry reuses its existing tag; never replace a previously built release.
    tag = f'v{version}'
    existing = subprocess.check_output(['git', 'ls-remote', 'origin', f'refs/tags/{tag}'], cwd=ROOT, text=True).strip()
    if existing:
        previous = existing.split()[0]
        check_existing_tag(ROOT, tag, previous, sha)
        sha = previous
    else:
        subprocess.run(['git', 'push', 'origin', f'{sha}:refs/tags/{tag}'], cwd=ROOT, check=True)
    with args.output.open('a', encoding='utf-8') as output:
        output.write(f'commit={sha}\ntag={tag}\nversion={version}\n')


if __name__ == '__main__':
    main()

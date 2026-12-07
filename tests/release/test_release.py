"""Release failures must be caught before assets reach GitHub."""
from datetime import datetime, timedelta, timezone
import importlib.util
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location('release', ROOT / 'scripts/release.py')
release = importlib.util.module_from_spec(spec)
spec.loader.exec_module(release)

CARGO_TOML = '[package]\nname = "x-switch"\nversion = "0.3.17"\nedition = "2021"\n'
CARGO_LOCK = ('version = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.229"\n\n'
              '[[package]]\nname = "x-switch"\nversion = "0.3.17"\n')
TAG = 'v0.3.17'
INSTALLER = 'x-switch_0.3.17_x64-setup.exe'
NOTES = '# x-switch\n\nFriendly release notes.\n'
# Mixed line endings and no trailing newline: the feed must carry these bytes unchanged.
SIGNATURE = 'untrusted comment: signature from x-switch\r\nRWQfixture==\ntrusted comment: version:0.3.17\nabc=='


class ReleaseTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / 'Cargo.toml').write_text(CARGO_TOML, encoding='utf-8', newline='\n')
        (self.root / 'Cargo.lock').write_text(CARGO_LOCK, encoding='utf-8', newline='\n')
        (self.root / 'docs').mkdir()
        (self.root / 'docs/RELEASE_NOTES.md').write_text(NOTES, encoding='utf-8', newline='\n')
        self.build = self.root / 'target/release'
        self.build.mkdir(parents=True)
        self.installer = self.build / INSTALLER
        self.installer.write_bytes(b'MZ installer fixture')
        self.signature = self.build / (INSTALLER + '.sig')
        self.signature.write_bytes(SIGNATURE.encode('utf-8'))
        self.output = self.root / '.tmp/release-assets'

    def assemble(self, **overrides):
        args = dict(installer=self.installer, signature=self.signature, output=self.output, tag=TAG)
        args.update(overrides)
        return release.assemble(self.root, args['installer'], args['signature'], args['output'], args['tag'])

    def test_versions_agree_and_match_tag(self):
        self.assertEqual(release.version(self.root), '0.3.17')
        self.assertEqual(release.version(self.root, TAG), '0.3.17')

    def test_tag_cannot_publish_a_different_version(self):
        for tag in ['main', '0.3.17', 'v0.3.1', 'v0.3.170', 'v0.3.17; echo unsafe', '../v0.3.17']:
            with self.subTest(tag=tag), self.assertRaisesRegex(ValueError, 'Expected tag'):
                release.version(self.root, tag)

    def test_disagreeing_version_files_are_rejected(self):
        (self.root / 'Cargo.lock').write_text(CARGO_LOCK.replace('0.3.17', '0.3.0'), encoding='utf-8')
        with self.assertRaisesRegex(ValueError, 'disagree'):
            release.version(self.root)

    def test_missing_lock_entry_is_rejected(self):
        (self.root / 'Cargo.lock').write_text(CARGO_LOCK.replace('"x-switch"', '"other"'), encoding='utf-8')
        with self.assertRaisesRegex(ValueError, 'disagree'):
            release.version(self.root)

    def test_malformed_version_is_rejected(self):
        for name in ['Cargo.toml', 'Cargo.lock']:
            path = self.root / name
            path.write_text(path.read_text(encoding='utf-8').replace('0.3.17', '0.3.17-beta'), encoding='utf-8')
        with self.assertRaisesRegex(ValueError, 'major.minor.patch'):
            release.version(self.root)

    def test_repository_versions_agree(self):
        current = release.version()
        self.assertRegex(current, r'^\d+\.\d+\.\d+$')

    def test_print_version(self):
        result = subprocess.run([sys.executable, str(ROOT / 'scripts/release.py'), '--print-version'],
                                capture_output=True, text=True, check=True)
        self.assertEqual(result.stdout.strip(), release.version())

    def test_assembles_feed_and_checksums(self):
        before = datetime.now(timezone.utc).replace(microsecond=0)
        self.assertEqual(self.assemble(), '0.3.17')
        names = sorted(p.name for p in self.output.iterdir())
        self.assertEqual(names, sorted([INSTALLER, INSTALLER + '.sig', 'latest.json', 'SHA256SUMS.txt']))
        self.assertEqual((self.output / INSTALLER).read_bytes(), self.installer.read_bytes())
        self.assertEqual((self.output / (INSTALLER + '.sig')).read_bytes(), self.signature.read_bytes())

        raw = (self.output / 'latest.json').read_bytes()
        self.assertNotIn(b'\r', raw)
        feed = json.loads(raw.decode('utf-8'))
        self.assertEqual(set(feed), {'version', 'notes', 'pub_date', 'url', 'signature'})
        self.assertEqual(feed['version'], '0.3.17')
        self.assertEqual(feed['notes'], NOTES)
        self.assertEqual(feed['signature'], SIGNATURE)
        self.assertEqual(feed['url'], 'https://github.com/alexander-north/x-switch/releases/download/'
                                      'v0.3.17/x-switch_0.3.17_x64-setup.exe')
        self.assertRegex(feed['pub_date'], r'^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$')
        published = datetime.fromisoformat(feed['pub_date'].replace('Z', '+00:00'))
        self.assertTrue(before <= published <= datetime.now(timezone.utc) + timedelta(seconds=1))

        raw_sums = (self.output / 'SHA256SUMS.txt').read_bytes()
        self.assertNotIn(b'\r', raw_sums)
        self.assertTrue(raw_sums.endswith(b'\n'))
        lines = raw_sums.decode('utf-8').splitlines()
        self.assertEqual(sorted(line.split('  ', 1)[1] for line in lines),
                         sorted([INSTALLER, INSTALLER + '.sig', 'latest.json']))
        for line in lines:
            digest, name = line.split('  ', 1)
            self.assertRegex(digest, r'^[0-9a-f]{64}$')
            self.assertEqual(digest, release.sha256(self.output / name))

    def test_refuses_non_empty_output(self):
        self.output.mkdir(parents=True)
        (self.output / 'stale.exe').write_bytes(b'MZ old')
        with self.assertRaisesRegex(ValueError, 'empty'):
            self.assemble()
        self.assertEqual([p.name for p in self.output.iterdir()], ['stale.exe'])

    def test_accepts_existing_empty_output(self):
        self.output.mkdir(parents=True)
        self.assemble()
        self.assertTrue((self.output / 'latest.json').is_file())

    def test_refuses_wrong_installer_name(self):
        for name in ['x-switch.exe', 'x-switch_0.3.16_x64-setup.exe', 'x-switch_0.3.17_x86-setup.exe']:
            other = self.build / name
            other.write_bytes(b'MZ fixture')
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, 'Expected installer'):
                self.assemble(installer=other)
        self.assertFalse(self.output.exists())

    def test_refuses_missing_or_non_executable_installer(self):
        self.installer.unlink()
        with self.assertRaisesRegex(ValueError, 'Expected installer'):
            self.assemble()
        self.installer.write_bytes(b'not a PE file')
        with self.assertRaisesRegex(ValueError, 'Windows executable'):
            self.assemble()
        self.assertFalse(self.output.exists())

    def test_refuses_bad_signature(self):
        with self.assertRaisesRegex(ValueError, 'Expected signature'):
            self.assemble(signature=self.build / 'other.sig')
        self.signature.write_bytes(b' \n')
        with self.assertRaisesRegex(ValueError, 'empty'):
            self.assemble()
        self.signature.unlink()
        with self.assertRaisesRegex(ValueError, 'Expected signature'):
            self.assemble()
        self.assertFalse(self.output.exists())

    def test_refuses_tag_mismatch(self):
        with self.assertRaisesRegex(ValueError, 'Expected tag'):
            self.assemble(tag='v0.3.18')
        with self.assertRaisesRegex(ValueError, 'requires a tag'):
            self.assemble(tag=None)
        self.assertFalse(self.output.exists())


if __name__ == '__main__':
    unittest.main()

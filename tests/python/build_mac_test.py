import importlib.util
import io
import json
import os
from pathlib import Path
import ssl
import subprocess
import sys
import tempfile
import unittest
import urllib.error
from unittest.mock import patch


ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / 'worker'))
import model_setup

spec = importlib.util.spec_from_file_location('build_engine', ROOT / 'scripts/build-engine.py')
engine = importlib.util.module_from_spec(spec)
spec.loader.exec_module(engine)


class SupportDownloadTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        cache = patch.object(engine, 'CACHE', Path(temp.name))
        cache.start()
        self.addCleanup(cache.stop)

    @staticmethod
    def response(data, size=None):
        stream = io.BytesIO(data)
        stream.headers = {'Content-Length': str(size or len(data))}
        return stream

    @patch('time.sleep')
    @patch.object(model_setup, 'open_https')
    def test_retry_ssl_eof_and_short_read_then_reuse_valid_cache(self, request, sleep):
        url = 'https://example.test/revision/config.json'
        request.side_effect = [urllib.error.URLError(ssl.SSLEOFError()), self.response(b'{', 2),
                               self.response(b'{}'), self.response(b'[]')]
        self.assertEqual(engine.support_file(url, json.loads), b'{}')
        self.assertEqual(engine.support_file(url, json.loads), b'{}')
        self.assertEqual(request.call_count, 3)
        self.assertEqual(sleep.call_count, 2)
        next((engine.CACHE / 'model-support').iterdir()).write_bytes(b'broken')
        self.assertEqual(engine.support_file(url, json.loads), b'[]')

    @patch.object(model_setup, 'open_https')
    def test_no_cache_for_invalid_pointer_or_certificate_failure(self, request):
        url = 'https://example.test/revision/model.bin'
        request.side_effect = [self.response(b'oid sha256:wrong\nsize 12'),
                               urllib.error.URLError(ssl.SSLCertVerificationError())]
        with self.assertRaisesRegex(ValueError, '模型清单'):
            engine.support_file(url, lambda data: engine.validate_pointer(data, model_setup.PACK[0]))
        with self.assertRaises(urllib.error.URLError):
            engine.support_file(url, json.loads)
        self.assertEqual(request.call_count, 2)
        self.assertFalse(list((engine.CACHE / 'model-support').iterdir()))


@unittest.skipIf(os.name == 'nt', 'macOS build entry point requires bash')
class MacBuildTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix='DaoWave build ')
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.script = self.root / 'build-mac.sh'
        self.script.write_bytes((ROOT / 'build-mac.sh').read_bytes())
        self.log = self.root / 'commands'
        self.env = {**os.environ, 'PATH': str(self.root) + ':' + os.environ['PATH'],
                    'PYTHON': str(self.root / 'python3.11'), 'CARGO_TARGET_DIR': 'my target',
                    'MAC_VERSION': '14.5', 'ARCH': 'arm64'}
        for name, content in {
            'uname': 'if [ "$1" = -s ]; then echo Darwin; else echo "$ARCH"; fi',
            'sw_vers': 'echo "$MAC_VERSION"',
            'rustc': 'echo "host: aarch64-apple-darwin"; echo "release: 1.94.0"',
            'node': 'case "$1" in -v) echo v22.15.0;; -p) echo 0.1.0;; esac',
            'xcrun': 'exit 0', 'cmake': 'exit 0', 'cargo': 'exit 0',
            'python3.11': 'exit 0', 'lipo': 'exit 0',
            'npm': """echo "$PLAYER_MLX $*" >>commands
if [ "$1" = run ]; then
  [ -z "$FAIL_BUILD" ] || exit 7
  mkdir -p "$CARGO_TARGET_DIR/release/bundle/dmg"
  echo dmg >"$CARGO_TARGET_DIR/release/bundle/dmg/DaoWave_0.1.0_aarch64.dmg"
fi"""
        }.items():
            path = self.root / name
            path.write_text('#!/bin/sh\n' + content + '\n')
            path.chmod(0o755)

    def invoke(self, *args):
        return subprocess.run(['/bin/bash', str(self.script), *args], cwd=self.root.parent,
                              env=self.env, capture_output=True, text=True)

    def test_preflight_and_rejection_do_not_install(self):
        self.assertEqual(self.invoke('--check').returncode, 0)
        self.assertNotEqual(self.invoke('--unknown').returncode, 0)
        self.env['MAC_VERSION'] = '13.5'
        self.assertNotEqual(self.invoke('--mlx').returncode, 0)
        self.env['ARCH'] = 'x86_64'
        self.assertIn('Rosetta', self.invoke().stderr)
        self.assertFalse(self.log.exists())

    def test_uv_fallback_and_standard_build_on_new_mac(self):
        self.env.pop('PYTHON')
        for name, command in [('python3.11', 'exit 1'), ('uv', 'echo "$PWD/python3.11"')]:
            path = self.root / name if name == 'uv' else self.root / 'missing' / name
            path.parent.mkdir(exist_ok=True)
            path.write_text('#!/bin/sh\n' + command + '\n')
            path.chmod(0o755)
        self.env['PATH'] = str(self.root / 'missing') + ':' + self.env['PATH']
        result = self.invoke('--no-mlx')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('0 run desktop:build', self.log.read_text())

    def test_default_lite_and_failure_propagation(self):
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('1 run desktop:build', self.log.read_text())
        self.env['MAC_VERSION'] = '13.5'
        self.assertEqual(self.invoke('--lite').returncode, 0)
        self.assertIn('0 run desktop:lite', self.log.read_text())
        self.env['FAIL_BUILD'] = '1'
        result = self.invoke()
        self.assertEqual(result.returncode, 7)
        self.assertNotIn('构建完成', result.stdout)

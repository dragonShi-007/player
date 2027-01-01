import hashlib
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
import sound_filter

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

    @patch.object(model_setup, 'open_https')
    def test_mirror_downloads_pinned_pointers_and_verified_configs(self, request):
        worker = engine.CACHE / 'worker'
        worker.mkdir()
        (worker / 'preprocessor_config.json').write_bytes(b'{}')
        payloads = [self.response(f"oid sha256:{w['sha256']}\nsize {w['size']}\n".encode())
                    for w in model_setup.PACK]
        request.side_effect = payloads + [self.response(b'{}') for _ in engine.SUPPORT_SHA256]
        expected = {k: hashlib.sha256(b'{}').hexdigest() for k in engine.SUPPORT_SHA256}
        with patch.object(sys, 'path', sys.path.copy()), \
                patch.dict(os.environ, {'HF_ENDPOINT': '', 'MODEL_CDN': 'https://cdn.example.test/'}), \
                patch.object(engine, 'WORKER', worker), patch.object(engine, 'SUPPORT_SHA256', expected):
            engine.fetch_support()
            os.environ['HF_ENDPOINT'] = 'https://another.example.test'
            (worker / 'whisper' / 'config.json').write_bytes(b'broken')
            engine.fetch_support()
            self.assertEqual((worker / 'whisper' / 'config.json').read_bytes(), b'{}')
            with self.assertRaisesRegex(ValueError, 'SHA-256'):
                engine.validate_support(b'[]', 'config.json')
        urls = [call.args[0] for call in request.call_args_list]
        self.assertEqual(len(urls), len(model_setup.PACK) + len(expected))
        self.assertTrue(all(url.startswith('https://hf-mirror.com/') for url in urls))
        self.assertEqual((worker / 'whisper' / 'mirror.txt').read_text(), 'https://cdn.example.test')

    def test_endpoint_override_must_be_https_and_not_embed_secrets(self):
        for url in ('///', 'http://server', 'https://user:secret@server', 'https://server/?key=abc'):
            with patch.dict(os.environ, {'HF_ENDPOINT': url}), self.assertRaises(ValueError):
                engine.https_directory('HF_ENDPOINT')
        with patch.dict(os.environ, {'HF_ENDPOINT': 'https://mirror.test/hf/'}):
            self.assertEqual(engine.https_directory('HF_ENDPOINT'), 'https://mirror.test/hf')

    @patch.object(model_setup, 'open_https')
    def test_yamnet_pinned_mirror_hash_and_offline_reuse(self, request):
        worker = engine.CACHE / 'worker'
        data = b'test classifier'
        request.side_effect = [self.response(b'x' * len(data)), self.response(data)]
        with patch.object(engine, 'WORKER', worker), patch.dict(os.environ, {'HF_ENDPOINT': ''}), \
                patch.multiple(sound_filter, SIZE=len(data), SHA256=hashlib.sha256(data).hexdigest()):
            with self.assertRaisesRegex(ValueError, 'YAMNet'):
                engine.fetch_sound_classifier()
            path = worker / 'whisper/yamnet.onnx'
            self.assertFalse(path.exists())
            engine.fetch_sound_classifier()
            self.assertEqual(request.call_args.args[0], 'https://hf-mirror.com/' + sound_filter.RESOURCE)
            engine.fetch_sound_classifier()
            path.write_bytes(b'bad')
            engine.fetch_sound_classifier()
            self.assertEqual(path.read_bytes(), data)
            self.assertEqual(request.call_count, 2)


class EngineReuseTests(unittest.TestCase):
    def test_only_rebuild_changed_engine_and_still_self_check(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            worker = root / 'worker'
            worker.mkdir()
            (worker / 'pipeline.py').write_text('first')
            (root / 'scripts').mkdir()
            (root / 'scripts/build-desktop.mjs').write_text('build')
            (root / 'src-tauri/binaries').mkdir(parents=True)
            executable = root / 'src-tauri/binaries/learning-engine-aarch64-apple-darwin'

            def build(dist, name):
                self.assertEqual(dist / name, executable)
                executable.write_bytes(b'engine')
                executable.chmod(0o755)

            with (patch.multiple(engine, ROOT=root, WORKER=worker, CACHE=root / '.runtime-cache'),
                  patch.object(engine.os, 'chdir'), patch.object(engine, 'sys') as system,
                  patch.object(engine.platform, 'machine', return_value='arm64'),
                  patch.object(engine.importlib.metadata, 'distributions', return_value=[]),
                  patch.dict(os.environ, {'PLAYER_MLX': '0'}),
                  patch.object(engine, 'fetch_support') as fetch,
                  patch.object(engine, 'build_executable', side_effect=build) as compile_engine,
                  patch.object(engine.subprocess, 'run') as check,
                  patch.object(engine, 'package_ffmpeg') as ffmpeg):
                system.platform = 'darwin'
                system.version = '3.11.1'
                system.version_info = (3, 11, 1)
                system.maxsize = 2**63 - 1
                engine.main()
                engine.main()
                self.assertEqual(compile_engine.call_count, 1)
                self.assertEqual(fetch.call_count, 1)
                self.assertEqual(check.call_count, 2)
                self.assertEqual(ffmpeg.call_count, 2)
                system.argv = ['scripts/build-engine.py', '--fast']
                engine.main()
                self.assertEqual(check.call_count, 2)
                self.assertTrue(ffmpeg.call_args.kwargs['quick'])
                (worker / 'pipeline.py').write_text('second')
                engine.main()
                os.environ['PLAYER_MLX'] = '1'
                engine.main()
                executable.write_bytes(b'corrupt')
                engine.main()
                self.assertEqual(compile_engine.call_count, 4)
                self.assertEqual(check.call_count, 5)
                self.assertFalse(ffmpeg.call_args.kwargs['quick'])
                self.assertEqual(executable.read_bytes(), b'engine')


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
            'rustc': 'echo "$RUSTUP_DIST_SERVER $RUSTUP_UPDATE_ROOT" >rust-mirrors; echo "host: aarch64-apple-darwin"; echo "release: 1.94.0"',
            'node': 'case "$1" in -v) echo v22.15.0;; -p) echo 0.1.0;; esac',
            'xcrun': 'exit 0', 'cmake': 'exit 0', 'cargo': 'exit 0',
            'python3.11': 'exit 0',
            'lipo': '''if [ "$1" = -archs ]; then echo "$BINARY_ARCH"; exit 0; fi
[ "$#" = 3 ] && [ -x "$1" ] && [ "$2" = -verify_arch ] && [ "$3" = arm64 ] || exit 2
[ "${BINARY_ARCH:-arm64}" = arm64 ]''',
            'codesign': '[ "$1" = --verify ] && [ -d "$4" ]',
            'pgrep': '[ "$APP_RUNNING" = 1 ]',
            'open': '[ "$#" = 1 ] && [ -d "$1" ] && echo "$1" >opened',
            'hdiutil': '[ "$1" = verify ] && [ -s "$2" ] && [ -z "$BAD_DMG" ]',
            'npm': """echo "$PIP_INDEX_URL" >pip-index
echo "$PLAYER_MLX $*" >>commands
if [ "$1" = run ]; then
  [ -z "$FAIL_BUILD" ] || exit 7
  app="$CARGO_TARGET_DIR/release/bundle/macos/DaoWave.app/Contents/MacOS"
  mkdir -p "$app" "$CARGO_TARGET_DIR/release/bundle/dmg"
  echo binary >"$app/DaoWave"
  chmod +x "$app/DaoWave"
  if [ "$4" = --fast ]; then
    echo "$CARGO_PROFILE_RELEASE_LTO $CARGO_PROFILE_RELEASE_INCREMENTAL" >profile
  else
    echo dmg >"$CARGO_TARGET_DIR/release/bundle/dmg/DaoWave_0.1.0_aarch64.dmg"
  fi
fi"""
        }.items():
            path = self.root / name
            path.write_text('#!/bin/sh\n' + content + '\n')
            path.chmod(0o755)

    def invoke(self, *args):
        return subprocess.run(['/bin/bash', str(self.script), *args], cwd=self.root.parent,
                              env=self.env, capture_output=True, text=True)

    def test_toolchain_and_pip_mirrors_are_local_to_the_build(self):
        for key in ('PIP_INDEX_URL', 'RUSTUP_DIST_SERVER', 'RUSTUP_UPDATE_ROOT'):
            self.env.pop(key, None)
        result = self.invoke()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / 'rust-mirrors').read_text().strip(), 'https://rsproxy.cn https://rsproxy.cn/rustup')
        self.assertEqual((self.root / 'pip-index').read_text().strip(), 'https://pypi.tuna.tsinghua.edu.cn/simple')
        self.env['PIP_INDEX_URL'] = 'https://mirror.example.test/simple'
        self.assertEqual(self.invoke().returncode, 0)
        self.assertEqual((self.root / 'pip-index').read_text().strip(), self.env['PIP_INDEX_URL'])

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

    def test_verify_existing_bundle_without_triggering_a_build(self):
        missing = self.invoke('--verify-only')
        self.assertNotEqual(missing.returncode, 0)
        self.assertIn('应用主程序缺失', missing.stderr)
        self.assertFalse(self.log.exists())
        self.assertEqual(self.invoke().returncode, 0)
        previous = self.log.read_text()
        self.env['FAIL_BUILD'] = '1'
        result = self.invoke('--verify-only')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('校验通过', result.stdout)
        self.env['BINARY_ARCH'] = 'x86_64'
        result = self.invoke('--verify-only')
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('实际架构为 x86_64', result.stderr)
        self.env['BINARY_ARCH'] = 'arm64'
        self.env['BAD_DMG'] = '1'
        self.assertIn('磁盘映像校验失败', self.invoke('--verify-only').stderr)
        self.assertEqual(self.log.read_text(), previous)

    def test_fast_and_open_only_use_the_test_app(self):
        app = self.root / 'my target/fast/release/bundle/macos/DaoWave.app'
        opened = self.root / 'opened'
        result = self.invoke('--fast')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(str(app), result.stdout)
        self.assertIn('run desktop:build -- --fast', self.log.read_text())
        self.assertEqual((self.root / 'profile').read_text().strip(), 'off true')
        self.assertFalse(opened.exists())
        self.assertFalse(list(self.root.rglob('*.dmg')))
        result = self.invoke('--open', '--no-mlx')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(opened.read_text().strip(), str(app))
        self.assertFalse(list(self.root.rglob('*.dmg')))
        self.assertNotEqual(self.invoke('--verify-only', '--fast').returncode, 0)

    def test_open_does_not_launch_on_failure_or_over_an_existing_instance(self):
        self.env['BINARY_ARCH'] = 'x86_64'
        self.assertNotEqual(self.invoke('--open').returncode, 0)
        self.assertFalse((self.root / 'opened').exists())
        self.env['BINARY_ARCH'] = 'arm64'
        self.env['APP_RUNNING'] = '1'
        result = self.invoke('--open')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn('已在运行', result.stdout)
        self.assertFalse((self.root / 'opened').exists())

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

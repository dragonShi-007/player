"""Run each irreversible Python audit hook in a fresh interpreter."""
import subprocess
import sys
from pathlib import Path
import unittest

WORKER = Path(__file__).resolve().parents[2] / 'worker'

PRELUDE = '''
from types import SimpleNamespace
import sys, socket
import desktop_privacy as privacy
import model_setup
def setup(source):
    privacy.enable(SimpleNamespace(install=source, install_only='whisper', input=None, study=False,
        offline_dir=None, gguf=None, lesson=False, transcript_only=False, translate_captions=False,
        embedded_captions=False))
def forbidden(fn, *args):
    try:
        fn(*args)
    except PermissionError:
        return
    raise AssertionError('unexpected permission')
url = next(model_setup.sources(model_setup.PACK[0], 'official'))[1]
def get(value):
    sys.audit('urllib.Request', value, None, {}, 'GET')
def check_closed():
    forbidden(get, url)
    forbidden(sys.audit, 'socket.getaddrinfo', 'localhost', 80, 0, 0, 0)
    with socket.socket() as sock:
        forbidden(sys.audit, 'socket.connect', sock, ('127.0.0.1', 11434))
        forbidden(sys.audit, 'socket.bind', sock, ('0.0.0.0', 8080))
        forbidden(sys.audit, 'socket.sendto', sock, ('127.0.0.1', 9999))
'''


class DesktopPrivacyTests(unittest.TestCase):
    def check_policy(self, body):
        result = subprocess.run([sys.executable, '-c', PRELUDE + body], cwd=WORKER, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_inference_and_offline_import_cannot_request_downloads(self):
        for mode in (None, 'offline', 'vocals-offline'):
            self.check_policy(f'setup({mode!r})\ncheck_closed()\nforbidden(privacy.download(url).__enter__)')

    def test_only_selected_https_weights_and_trusted_redirects(self):
        self.check_policy('''
setup('official')
check_closed()
forbidden(privacy.download(url + '?media=private').__enter__)
forbidden(privacy.download(next(model_setup.sources(model_setup.PACK[1], 'official'))[1]).__enter__)
with privacy.download(url):
    get(url)
    get('https://cas-bridge.xethub.hf.co/download?signature=123')
    forbidden(get, 'https://huggingface.co.invalid/file')
    forbidden(get, 'https://user@huggingface.co/download')
    forbidden(get, 'http://huggingface.co/file')
    forbidden(sys.audit, 'urllib.Request', url, b'private', {}, 'POST')
check_closed()
''')

    def test_https_reader_sends_only_a_get_and_resume_offset(self):
        self.check_policy('''
import urllib.request
from unittest.mock import patch
from email.message import Message
from io import BytesIO
from urllib.response import addinfourl
setup('official')
def intercept(self, request):
    assert request.full_url == url
    assert request.data is None and request.get_method() == 'GET'
    assert request.get_header('Range') == 'bytes=100-'
    assert not request.has_header('Cookie') and not request.has_header('Authorization')
    response = addinfourl(BytesIO(b'part'), Message(), url, 206)
    response.msg = 'partial'
    return response
with patch.object(urllib.request.HTTPSHandler, 'https_open', intercept):
    with model_setup.open_https(url, 100) as response:
        assert response.read() == b'part'
check_closed()
''')

    def test_vocals_cdn_and_exception_cleanup(self):
        self.check_policy('''
setup('vocals')
try:
    with privacy.download(model_setup.VOCALS['url']):
        get('https://release-assets.githubusercontent.com/model?signature=123')
        forbidden(get, url)
        raise ValueError('interrupted')
except ValueError:
    pass
check_closed()
''')

    def test_model_install_cannot_receive_media(self):
        result = subprocess.run([sys.executable, 'pipeline.py', '--desktop', '--install', 'official',
                                 '--input', 'example.mkv'], cwd=WORKER, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('模型下载不能与媒体处理'.encode(), result.stderr)

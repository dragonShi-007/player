"""Run from the repo root after npm run build:nas and pip install -r nas/requirements.txt."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
import wave

from aiohttp import BasicAuth
from aiohttp.test_utils import TestClient, TestServer

from nas.server import create_app
from nas.ai import routes


class NasTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = root = Path(tmp.name)
        media = root / 'media'
        media.mkdir()
        (root / 'password').write_text('test-password-only')
        (media / 'hidden.wav').symlink_to(root / 'password')
        with wave.open(str(media / 'private.wav'), 'wb') as wav:
            wav.setparams((1, 2, 16000, 0, 'NONE', ''))
            wav.writeframes(b'\x00\x20' * 32000)
        (root / 'ai.json').write_bytes(Path('nas/ai.example.json').read_bytes())
        self.client = TestClient(TestServer(create_app(media, root, root, root)))
        await self.client.start_server()
        self.addAsyncCleanup(self.client.close)
        self.auth = {'Authorization': BasicAuth('dao', 'test-password-only').encode()}
        self.library = await (await self.client.get('/api/library', headers=self.auth)).json()
        self.key = self.library['files'][0]['id']

    async def test_auth_range_and_consent(self):
        self.assertEqual(len(self.library['files']), 1)
        path = '/api/media/' + self.key
        for url in ['/', '/api/library', path]:
            self.assertEqual((await self.client.get(url)).status, 401)
        part = await self.client.get(path, headers={**self.auth, 'Range': 'bytes=0-3'})
        self.assertEqual(part.status, 206)
        self.assertEqual(await part.read(), b'RIFF')
        self.assertEqual((await self.client.post('/api/jobs/' + self.key, headers=self.auth)).status, 403)
        (self.root / 'media/private.wav').write_text('changed')
        self.assertEqual((await self.client.get(path, headers=self.auth)).status, 404)

    async def test_local_recognition_cache_exports_original_without_translation(self):
        model = self.root / 'small'
        model.mkdir()
        for name in ('config.json', 'tokenizer.json', 'model.bin'):
            (model / name).write_text('{}')
        directory = self.root / self.key
        directory.mkdir()
        source = self.root / 'media/private.wav'
        sig = dict(file=source.name, size=source.stat().st_size, mtime=source.stat().st_mtime_ns,
                   track=0, channel='all')
        weight = (model / 'model.bin').stat()
        key = dict(version=1, source=sig, model=str(model.resolve()), modelSize=weight.st_size,
                   modelMtime=weight.st_mtime_ns, language='mixed', device='cpu')
        doc = dict(key=key, language='mixed', segments=[
            dict(start=0.1, end=1.3, text='Hello', language='en', words=[])])
        (directory / 'recognition.json').write_text(json.dumps(doc))
        path = '/api/jobs/' + self.key
        posted = await self.client.post(path, headers={**self.auth, 'X-DaoWave-Models': self.library['version']})
        self.assertEqual(posted.status, 202)
        for _ in range(200):
            result = await (await self.client.get(path, headers=self.auth)).json()
            if not result['busy']:
                break
            await asyncio.sleep(0.1)
        self.assertEqual(result['task']['progress'], 100, result)
        self.assertEqual(result['rows'][0]['zh'], '')
        self.assertIn('Hello', (directory / 'bilingual.srt').read_text())

    async def test_only_local_models(self):
        config = self.root / 'ai.json'
        base = json.loads(config.read_text())
        for invalid in ({'models': {}}, {'video': {'speech': 'small', 'translation': 'test:cloud'}},
                        {'video': {'speech': '../other', 'translation': None}},
                        {'music': {'speech': 'small', 'translation': 'https://example.org'}},
                        {'music': {'speech': 'small', 'translation': None, 'url': 'http://example.org'}}):
            config.write_text(json.dumps({**base, **invalid}))
            with self.assertRaises(ValueError):
                routes(self.root, self.root)
        base['music'] = {'speech': 'tiny', 'translation': 'qwen2.5:3b'}
        config.write_text(json.dumps(base))
        self.assertEqual(routes(self.root, self.root)['music'], (self.root / 'tiny', 'qwen2.5:3b'))

"""Run from the repo root after npm run build:nas and pip install -r nas/requirements.txt."""
import asyncio
import json
from pathlib import Path
import tempfile
import unittest
import wave

from aiohttp import BasicAuth, web
from aiohttp.test_utils import TestClient, TestServer

from nas.server import create_app
from nas.ai import exchange, routes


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
        self.calls = []

        async def speech(request):
            data = await request.post()
            self.calls.append(data['file'].filename)
            return web.json_response({'language': 'english', 'segments': [
                {'start': 0.1, 'end': 1.3, 'text': 'Hello'}]})

        async def chat(request):
            self.calls.append((await request.json())['model'])
            return web.json_response({'message': {'content': '{"zh":"你好"}'}})

        fake = web.Application(client_max_size=2000000)
        fake.router.add_post('/speech', speech)
        fake.router.add_post('/chat', chat)
        service = TestServer(fake)
        await service.start_server()
        self.addAsyncCleanup(service.close)
        settings = {'video': {'speech': 'local'}, 'music': {'speech': 'cloud', 'translation': 'chat'},
                    'models': {'local': dict(provider='whisper', model='small'),
                               'cloud': dict(provider='openai', model='asr', url=str(service.make_url('/speech'))),
                               'chat': dict(provider='ollama', model='chat', url=str(service.make_url('/chat')))}}
        (root / 'ai.json').write_text(json.dumps(settings))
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

    async def test_worker_to_compatible_asr_and_ollama_then_cache(self):
        path = '/api/jobs/' + self.key
        for _ in range(2):
            posted = await self.client.post(path, headers={**self.auth, 'X-DaoWave-Models': self.library['version']})
            self.assertEqual(posted.status, 202)
            for _ in range(200):
                result = await (await self.client.get(path, headers=self.auth)).json()
                if not result['busy']:
                    break
                await asyncio.sleep(0.1)
            self.assertEqual(result['task']['progress'], 100, result)
            self.assertEqual(result['rows'][0]['zh'], '你好')
        self.assertEqual(self.calls, ['clip.wav', 'chat'])
        self.assertIn('Hello', (self.root / self.key / 'bilingual.srt').read_text())

    async def test_bailian_wire_format_and_secret(self):
        settings = json.loads(Path('nas/ai.example.json').read_text())
        settings['video'] = {'speech': 'asr', 'translation': 'translate'}
        (self.root / 'ai.json').write_text(json.dumps(settings))
        (self.root / 'bailian.key').write_text('example-token')
        speech, chat = routes(self.root, self.root)['video']

        class Reply:
            status = 200
            async def __aenter__(self):
                self.content = self
                return self
            async def __aexit__(self, *args):
                pass
            async def iter_chunked(self, size):
                yield b'{"output":{"sentences":[]},"choices":[{"message":{"content":"ok"}}]}'

        class Client:
            def post(self, url, **kwargs):
                self.options = kwargs
                return Reply()

        client = Client()
        await exchange(client, speech, {'op': 'speech', 'audio': 'YWJj'})
        self.assertFalse(client.options['allow_redirects'])
        self.assertEqual(client.options['headers']['Authorization'], 'Bearer example-token')
        content = client.options['json']['input']['messages'][0]['content'][0]
        self.assertEqual(content['input_audio']['data'], 'data:audio/wav;base64,YWJj')
        answer = await exchange(client, chat, {'op': 'translation', 'prompt': 'Hello'})
        self.assertEqual(answer['message']['content'], 'ok')
        self.assertFalse(client.options['json']['enable_thinking'])

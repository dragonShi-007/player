"""Authenticated, single-household NAS player. The browser only supplies opaque IDs."""
import asyncio
import base64
import hashlib
import hmac
import json
import os
from pathlib import Path
import sys
import tempfile

from aiohttp import ClientSession, ClientTimeout, web

from .ai import ProviderError, exchange, routes

ROOT = Path(__file__).resolve().parents[1]
VIDEO = {'.mp4', '.m4v', '.mov', '.webm', '.mkv'}
MUSIC = {'.mp3', '.m4a', '.aac', '.flac', '.ogg', '.opus', '.wav'}


def media_id(root, path):
    info = path.stat()
    signature = f'{path.relative_to(root)}\0{info.st_size}\0{info.st_mtime_ns}'
    return hashlib.sha256(os.fsencode(signature)).hexdigest()


def scan(root):
    files = {}
    for folder, dirs, names in os.walk(root):
        dirs[:] = [d for d in dirs if not d.startswith(('.', '@', '#'))]
        for name in names:
            path = Path(folder) / name
            ext = path.suffix.lower()
            if name.startswith('.') or ext not in VIDEO | MUSIC or path.is_symlink():
                continue
            try:
                if path.is_file():
                    key = media_id(root, path)
                    files[key] = dict(id=key, name=str(path.relative_to(root)),
                                      kind='video' if ext in VIDEO else 'music')
            except OSError:
                continue
    return dict(sorted(files.items(), key=lambda pair: pair[1]['name'].casefold()))


def read_rows(path):
    if not path.exists():
        return []
    segments = json.loads(path.read_text(encoding='utf8'))['segments']
    return [compact(row) for row in segments]


def compact(row):
    return {field: row.get(field) for field in ('start', 'end', 'text', 'zh', 'translationStatus')}


class Library:
    def __init__(self, media, data, config, models):
        self.media, self.data = media, data
        self.routes = routes(config, models)
        self.labels = {k: [p['label'] if p else '仅原文' for p in pair] for k, pair in self.routes.items()}
        self.version = hashlib.sha256(json.dumps(self.labels).encode()).hexdigest()
        self.files = {}
        self.task = None
        self.status = {}
        self.rows = []
        self.scanning = asyncio.Lock()

    async def index(self, request):
        async with self.scanning:
            self.files = await asyncio.to_thread(scan, self.media)
        return web.json_response(dict(files=list(self.files.values()), models=self.labels, version=self.version))

    def lookup(self, request):
        key = request.match_info['key']
        item = self.files.get(key)
        if item:
            path = self.media / item['name']
            try:
                if path.resolve(strict=True) == path and media_id(self.media, path) == key:
                    return key, path, item['kind']
            except (OSError, RuntimeError):
                pass
        raise web.HTTPNotFound(text='文件已变化，请刷新媒体库')

    async def stream(self, request):
        _, path, _ = self.lookup(request)
        return web.FileResponse(path)

    async def status_for(self, request):
        key, _, _ = self.lookup(request)
        current = self.status.get('id') == key
        active = self.status.get('running')
        if current and (active or self.rows):
            rows = self.rows
        else:
            rows = await asyncio.to_thread(read_rows, self.data / key / 'transcript.json')
        return web.json_response(dict(rows=rows, task=self.status if current else {},
                                      busy=self.status['id'] if active else None))

    async def start(self, request):
        if request.headers.get('X-DaoWave-Models') != self.version:
            raise web.HTTPForbidden(text='请刷新页面，确认当前模型配置')
        key, path, kind = self.lookup(request)
        if self.task and not self.task.done():
            raise web.HTTPConflict(text='另一项识别正在运行，请稍后再试')
        speech, translation = self.routes[kind]
        if 'path' in speech:
            from importlib.util import find_spec
            if not find_spec('faster_whisper') or not (speech['path'] / 'model.bin').is_file():
                raise web.HTTPBadRequest(text='未找到本地语音模型，请检查镜像类型及 /models 目录')
        self.status = dict(id=key, running=True, progress=0, detail='正在准备识别')
        self.rows = []
        self.task = asyncio.create_task(self.run(key, path, kind, speech, translation))
        return web.json_response(self.status, status=202)

    async def run(self, key, path, kind, speech, translation):
        directory = self.data / key
        process = None
        try:
            directory.mkdir(exist_ok=True)
            args = [sys.executable, str(ROOT / 'worker/pipeline.py'), '--portable', '--transcript-only',
                    '--input', str(path), '--directory', str(directory), '--language', 'mixed']
            if kind == 'music':
                args.append('--audio-only')
            if 'path' in speech:
                args.extend(['--whisper-model', str(speech['path'])])
            else:
                args.extend(['--external-speech', speech['label']])
            if translation:
                args.extend(['--external-translation', '--translation-model', translation['label']])
            else:
                args.append('--original-only')
            process = await asyncio.create_subprocess_exec(
                *args, stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.DEVNULL, limit=2 * 1024 * 1024)
            async with ClientSession(timeout=ClientTimeout(total=180)) as client:
                async for line in process.stdout:
                    if line.startswith(b'@ai '):
                        request = json.loads(line[4:])
                        profile = speech if request['op'] == 'speech' else translation
                        answer = await exchange(client, profile, request)
                        process.stdin.write(json.dumps(answer, ensure_ascii=False).encode() + b'\n')
                        await process.stdin.drain()
                        continue
                    event = json.loads(line)
                    if event['stage'] == 'error':
                        continue
                    self.status.update(progress=event['progress'], detail=event['detail'])
                    if 'recognition' in event:
                        self.rows.append(compact(event['recognition']['segment']))
                    elif event['stage'] == 'extracted':
                        self.rows = await asyncio.to_thread(read_rows, directory / 'subtitle-progress.json')
                    elif 'translation' in event:
                        row = event['translation']
                        self.rows[row['id']].update(zh=row['zh'], translationStatus=row['translationStatus'])
            if await process.wait():
                raise RuntimeError()
            self.rows = await asyncio.to_thread(read_rows, directory / 'transcript.json')
            failed = sum(row['translationStatus'] == 'error' for row in self.rows)
            self.status.update(progress=100, detail=f'已保存 {len(self.rows)} 句' + (f'，{failed} 句翻译失败' if failed else ''))
        except ProviderError as error:
            self.status.update(detail=str(error), failed=True)
        except Exception:
            # Avoid logging provider bodies, keys, or local paths.
            self.status.update(failed=True, detail='生成失败，请检查音轨、模型文件、服务连接及数据目录权限')
        finally:
            if process and process.returncode is None:
                process.kill()
                await process.communicate()
            self.status['running'] = False

    async def close(self, app):
        if self.task and not self.task.done():
            self.task.cancel()
            await asyncio.gather(self.task, return_exceptions=True)


def create_app(media=Path('/media'), data=Path('/data'), config=Path('/config'), models=Path('/models')):
    password = (config / 'password').read_text().strip()
    if len(password) < 12 or not password.isascii():
        raise ValueError('请在 /config/password 设置至少 12 位 ASCII 密码')
    with tempfile.TemporaryFile(dir=data):
        pass
    expected = b'Basic ' + base64.b64encode(('dao:' + password).encode())
    library = Library(media.resolve(), data, config, models)

    @web.middleware
    async def auth(request, handler):
        if request.path == '/healthz':
            return web.Response(text='ok')
        if not hmac.compare_digest(request.headers.get('Authorization', '').encode(), expected):
            raise web.HTTPUnauthorized(headers={'WWW-Authenticate': 'Basic realm="DaoWave"'})
        response = await handler(request)
        response.headers.update({'Cache-Control': 'private, no-store', 'X-Content-Type-Options': 'nosniff',
                                 'Content-Security-Policy': "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; frame-ancestors 'none'; object-src 'none'"})
        return response

    app = web.Application(middlewares=[auth])
    app.on_cleanup.append(library.close)
    site = ROOT / 'dist-nas'
    async def home(request):
        return web.FileResponse(site / 'index.html')

    app.router.add_get('/', home)
    app.router.add_static('/assets/', site / 'assets')
    app.router.add_get('/api/library', library.index)
    app.router.add_get('/api/media/{key}', library.stream)
    app.router.add_get('/api/jobs/{key}', library.status_for)
    app.router.add_post('/api/jobs/{key}', library.start)
    return app


if __name__ == '__main__':
    web.run_app(create_app(), port=8080, access_log=None)

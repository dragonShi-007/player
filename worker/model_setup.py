import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import ssl
import urllib.error
import urllib.request
from urllib.parse import urlsplit


PACK = json.loads(Path(__file__).with_name('model-pack.json').read_text(encoding='utf8'))
VOCALS = {
    'label': 'UVR MDX 人声分离', 'name': 'UVR-MDX-NET-Voc_FT.onnx', 'size': 66762490,
    'sha256': '534b2070fcc7df514b13ef660dc8cbb328679c2374d04354a5c42bb14ecce111',
    'url': 'https://github.com/TRvlvr/model_repo/releases/download/all_public_uvr_models/UVR-MDX-NET-Voc_FT.onnx',
}
SUPPORT = ('config.json', 'tokenizer.json', 'vocabulary.json', 'preprocessor_config.json')
BLOCK = 1024 * 1024


class SecureRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, stream, code, message, headers, url):
        if not url.lower().startswith('https://'):
            raise ValueError('下载源重定向到非 HTTPS 地址')
        return super().redirect_request(request, stream, code, message, headers, url)


def open_https(url, offset=0):
    try:
        import certifi
        context = ssl.create_default_context(cafile=certifi.where())
    except ImportError:
        context = ssl.create_default_context()
    opener = urllib.request.build_opener(SecureRedirect(), urllib.request.HTTPSHandler(context=context))
    headers = {'User-Agent': 'BilingualPlayer/1.0', 'Accept-Encoding': 'identity'}
    if offset:
        headers['Range'] = f'bytes={offset}-'
    from desktop_privacy import download as download_scope
    with download_scope(url):
        return opener.open(urllib.request.Request(url, headers=headers), timeout=25)


def sources(item, source):
    if item == VOCALS:
        yield 'GitHub · UVR', item['url']
        return
    suffix = f"{item['repo']}/resolve/{item['revision']}/{item['name']}"
    if source in ('auto', 'china'):
        mirror = Path(__file__).with_name('whisper') / 'mirror.txt'
        if mirror.is_file():
            base = mirror.read_text(encoding='utf8').strip().rstrip('/')
            parsed = urlsplit(base)
            if parsed.scheme != 'https' or not parsed.hostname or parsed.username or parsed.password or parsed.query or parsed.fragment:
                raise ValueError('安装包中的下载地址无效')
            yield '发行方镜像', f"{base}/{item['name']}"
        yield 'HF Mirror', f'https://hf-mirror.com/{suffix}'
    if source in ('auto', 'official'):
        yield 'Hugging Face', f'https://huggingface.co/{suffix}'


def verified(path, item):
    if not path.is_file() or path.stat().st_size != item['size']:
        return False
    digest = hashlib.sha256()
    with path.open('rb') as stream:
        for chunk in iter(lambda: stream.read(BLOCK), b''):
            digest.update(chunk)
    return digest.hexdigest() == item['sha256']


def transfer(stream, partial, offset, size, report):
    with partial.open('ab' if offset else 'wb') as output:
        while offset < size:
            chunk = stream.read(min(BLOCK, size - offset))
            if not chunk:
                raise ValueError('连接提前结束')
            output.write(chunk)
            offset += len(chunk)
            report(offset)
        if stream.read(1):
            raise ValueError('文件超出预期大小')


def download(url, partial, size, report):
    offset = partial.stat().st_size if partial.exists() else 0
    with open_https(url, offset) as response:
        if response.status == 200:
            offset = 0
        elif response.status != 206 or response.headers.get('Content-Range') != f'bytes {offset}-{size - 1}/{size}':
            raise ValueError('服务器返回了错误的续传区间')
        length = response.headers.get('Content-Length')
        if length is not None and int(length) != size - offset:
            raise ValueError('下载长度不匹配')
        if 'text/html' in response.headers.get('Content-Type', ''):
            raise ValueError('下载源返回了网页')
        transfer(response, partial, offset, size, report)


def acquire(directory, item, source, offline, report):
    target = directory / item['name']
    partial = directory / (item['name'] + '.part')
    size = item['size']
    if verified(target, item):
        report(size, '复用已校验文件')
        return
    if partial.exists() and partial.stat().st_size >= size:
        if verified(partial, item):
            os.replace(partial, target)
            return
        partial.unlink()
    if source == 'offline':
        local = offline / item['name']
        if not local.is_file() or local.stat().st_size != size:
            raise ValueError(f"离线文件缺失或大小不符：{item['name']}")
        if partial.resolve() == local.resolve():
            raise ValueError('请另选离线模型目录')
        with local.open('rb') as stream:
            transfer(stream, partial, 0, size, lambda count: report(count, '离线复制'))
        if not verified(partial, item):
            partial.unlink()
            raise ValueError(f"离线文件校验失败：{item['name']}")
        os.replace(partial, target)
        return
    failures = []
    for label, url in sources(item, source):
        for attempt in range(2):
            try:
                existing = partial.stat().st_size if partial.exists() else 0
                report(existing, ('重试 ' if attempt else '连接 ') + label)
                if existing < size:
                    download(url, partial, size, lambda count: report(count, label))
                report(size, '校验 SHA-256')
                if not verified(partial, item):
                    partial.unlink(missing_ok=True)
                    raise ValueError('校验失败')
                os.replace(partial, target)
                return
            except urllib.error.HTTPError as error:
                failures.append(f'{label} HTTP {error.code}')
                if error.code == 416:
                    partial.unlink(missing_ok=True)
                elif 400 <= error.code < 500:
                    break
            except (OSError, http.client.HTTPException) as error:
                if getattr(error, 'errno', None) in (13, 28, 30):
                    raise
                failures.append(f'{label} 连接中断')
            except ValueError as error:
                failures.append(f'{label} {error}')
    raise ValueError(f"{item['label']} 下载失败（{'；'.join(dict.fromkeys(failures))}）。请重试或使用离线安装。")


def install_weights(directory, source, offline, emit, items=PACK):
    directory.mkdir(parents=True, exist_ok=True)
    total = sum(item['size'] for item in items)
    needed = 64 * BLOCK
    for item in items:
        target = directory / item['name']
        partial = directory / (item['name'] + '.part')
        if not target.is_file() or target.stat().st_size != item['size']:
            needed += item['size'] - (min(item['size'], partial.stat().st_size) if partial.exists() else 0)
    if shutil.disk_usage(directory).free < needed:
        raise ValueError(f'磁盘空间不足，需要至少 {needed / 1e9:.2f} GB 可用空间')
    completed = 0
    for item in items:
        def report(count, action):
            done = completed + count
            emit('installing', round(95 * done / total, 1),
                 f"{item['label']} · {action} · {done // 1000000} / {total // 1000000} MB")
        report(0, '检查本地文件')
        acquire(directory, item, source, offline, report)
        completed += item['size']


def whisper_test_features(extractor):
    import numpy as np
    # faster-whisper 1.2.1 默认只补 160 个采样点，1 秒输入只有 101 帧。
    # Large V3 Turbo 的编码器需要完整的 30 秒窗口，关闭尾部额外填充。
    features = extractor(np.zeros(30 * 16000, dtype='float32'), padding=0)
    if features.shape != (128, 3000):
        raise ValueError(f'Whisper Large V3 Turbo 需要 128 维音频特征和 3000 帧，实际为 {features.shape}，请检查语音预处理配置')
    return features


def verify_whisper(directory):
    from faster_whisper import WhisperModel
    recognizer = WhisperModel(str(directory), device='cpu', compute_type='int8', local_files_only=True)
    recognizer.encode(whisper_test_features(recognizer.feature_extractor))


def install(directory, source, offline, emit, only=None):
    if source in ('vocals', 'vocals-offline'):
        install_weights(directory, 'offline' if source == 'vocals-offline' else 'official', offline, emit, [VOCALS])
        emit('complete', 100, '人声分离模型已校验')
        return
    from embedded import load_translator
    support = Path(__file__).with_name('whisper')
    if only not in (None, 'whisper', 'gemma'):
        raise ValueError('未知的本地模型')
    if only != 'gemma' and not all((support / name).is_file() for name in SUPPORT):
        raise ValueError('安装包缺少语音模型配置，请重新安装完整版本')
    items = PACK if not only else [PACK[0 if only == 'whisper' else 1]]
    install_weights(directory, source, offline, emit, items)
    files = [item['name'] for item in items]
    if only != 'gemma':
        for name in SUPPORT:
            temporary = directory / (name + '.tmp')
            shutil.copyfile(support / name, temporary)
            os.replace(temporary, directory / name)
        files.extend(SUPPORT)
        emit('installing', 96, '验证语音识别引擎…')
        verify_whisper(directory)
    if only != 'whisper':
        emit('installing', 98, '验证本地翻译引擎…')
        translator = load_translator(directory / PACK[1]['name'], 512)
        translator.close()
    marker = directory / 'ready.tmp'
    try:
        previous = json.loads((directory / 'ready').read_text(encoding='utf8')) if only else {}
    except (OSError, ValueError):
        previous = {}
    sizes = previous if isinstance(previous, dict) else {}
    sizes.update({name: (directory / name).stat().st_size for name in files})
    marker.write_text(json.dumps(sizes), encoding='utf8')
    os.replace(marker, directory / 'ready')
    emit('installing', 100, '本地模型已就绪')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description='准备供其他电脑离线导入的模型目录')
    parser.add_argument('--directory', type=Path, default=Path('offline-models'))
    parser.add_argument('--source', choices=['auto', 'official', 'china'], default='auto')
    args = parser.parse_args()
    install_weights(args.directory, args.source, None, lambda stage, progress, message: print(message, flush=True))

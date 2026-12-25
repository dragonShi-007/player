import json
import os
from pathlib import Path
import platform
import subprocess
import sys
from urllib.parse import urlsplit


ROOT = Path(__file__).resolve().parents[1]
WORKER = ROOT / 'worker'
CACHE = ROOT / '.runtime-cache'
TARGETS = {
    ('win32', 'amd64'): 'x86_64-pc-windows-msvc',
    ('darwin', 'arm64'): 'aarch64-apple-darwin',
    ('darwin', 'x86_64'): 'x86_64-apple-darwin',
}


def fetch_support():
    sys.path.insert(0, str(WORKER))
    from model_setup import PACK, SUPPORT, open_https
    item = PACK[0]
    support = WORKER / 'whisper'
    support.mkdir(exist_ok=True)
    mirror = support / 'mirror.txt'
    base = os.environ.get('MODEL_CDN', '').strip().rstrip('/')
    if base:
        parsed = urlsplit(base)
        if parsed.scheme != 'https' or not parsed.hostname or parsed.username or parsed.password or parsed.query or parsed.fragment:
            raise ValueError('MODEL_CDN 必须是无凭据的 HTTPS 目录地址')
        mirror.write_text(base, encoding='utf8')
    else:
        mirror.unlink(missing_ok=True)
    for weight in PACK:
        pointer = f"https://huggingface.co/{weight['repo']}/raw/{weight['revision']}/{weight['name']}"
        with open_https(pointer) as response:
            lines = response.read(1024).decode('ascii').splitlines()
        if f"oid sha256:{weight['sha256']}" not in lines or f"size {weight['size']}" not in lines:
            raise ValueError(f"模型清单与上游不一致：{weight['name']}")
    for name in SUPPORT:
        url = f"https://huggingface.co/{item['repo']}/resolve/{item['revision']}/{name}"
        with open_https(url) as response:
            data = response.read(4 * 1024 * 1024)
        if not data or len(data) >= 4 * 1024 * 1024 or data.lstrip().startswith(b'<'):
            raise ValueError(f'语音配置文件无效：{name}')
        if name.endswith('.json'):
            json.loads(data)
        (support / name).write_bytes(data)


def main():
    target = TARGETS.get((sys.platform, platform.machine().lower()))
    if not target or sys.version_info[:2] != (3, 11) or sys.maxsize < 2**32:
        raise SystemExit('请使用目标平台的 64 位 Python 3.11（Windows x64 或 macOS Intel / Apple Silicon）')
    os.chdir(ROOT)
    CACHE.mkdir(exist_ok=True)
    fetch_support()
    binary = 'learning-engine-' + target
    dist = ROOT / 'src-tauri' / 'binaries'
    command = [sys.executable, '-m', 'PyInstaller', '--onefile', '--noconfirm', '--clean', '--noupx',
               '--name', binary, '--specpath', str(CACHE), '--workpath', str(CACHE / 'work'),
               '--distpath', str(dist), '--add-data', f'{WORKER / "model-pack.json"}:.',
               '--add-data', f'{WORKER / "whisper"}:whisper',
               '--copy-metadata', 'faster-whisper', '--copy-metadata', 'huggingface-hub']
    for module in ['faster_whisper', 'ctranslate2', 'av', 'llama_cpp', 'onnxruntime', 'certifi']:
        command.extend(['--collect-all', module])
    subprocess.run([*command, str(WORKER / 'pipeline.py')], check=True)
    executable = dist / (binary + ('.exe' if sys.platform == 'win32' else ''))
    subprocess.run([str(executable), '--self-check'], cwd=CACHE, check=True, timeout=120)


if __name__ == '__main__':
    main()

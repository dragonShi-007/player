import hashlib
import http.client
import importlib.metadata
import json
import os
from pathlib import Path
import platform
import shutil
import ssl
import subprocess
import sys
import tempfile
import time
import urllib.error
from urllib.parse import urlsplit


ROOT = Path(__file__).resolve().parents[1]
WORKER = ROOT / 'worker'
CACHE = ROOT / '.runtime-cache'
TARGETS = {
    ('darwin', 'arm64'): 'aarch64-apple-darwin',
    ('darwin', 'x86_64'): 'x86_64-apple-darwin',
}


def support_file(url, validate, resource=None, limit=4 * 1024 * 1024):
    """Cache only validated files at immutable, revision-specific URLs."""
    from model_setup import open_https
    directory = CACHE / 'model-support'
    directory.mkdir(parents=True, exist_ok=True)
    # The revision and digest are pinned, so a change of mirror does not invalidate the file.
    keys = [url] if not resource else [resource, url, 'https://hf-mirror.com/' + resource,
                                        'https://huggingface.co/' + resource]
    paths = [directory / hashlib.sha256(key.encode()).hexdigest() for key in dict.fromkeys(keys)]
    for candidate in paths:
        if candidate.is_file() and candidate.stat().st_size <= limit + 32:
            cached = candidate.read_bytes()
            data = cached[32:]
            if data and cached[:32] == hashlib.sha256(data).digest():
                try:
                    validate(data)
                    return data
                except ValueError:
                    continue
    path = paths[0]

    for attempt in range(3):
        try:
            with open_https(url) as response:
                data = response.read(limit)
                length = response.headers.get('Content-Length')
                if length and len(data) < min(int(length), limit):
                    raise http.client.IncompleteRead(data)
            break
        except (OSError, http.client.HTTPException) as error:
            if isinstance(error, urllib.error.HTTPError) and error.code not in (408, 429, 500, 502, 503, 504):
                raise
            if isinstance(getattr(error, 'reason', error), ssl.SSLCertVerificationError):
                raise
            if attempt == 2:
                raise RuntimeError(f'无法下载构建所需的模型配置，请检查网络或 HTTPS_PROXY 后重试：{url}') from error
            print(f'下载中断，准备第 {attempt + 1} 次重试：{url}', file=sys.stderr)
            time.sleep(2 ** attempt)

    if not data or len(data) >= limit or data.lstrip().startswith(b'<'):
        raise ValueError(f'模型配置文件无效：{url}')
    validate(data)
    with tempfile.TemporaryDirectory(dir=directory) as stage:
        temporary = Path(stage) / 'download'
        temporary.write_bytes(hashlib.sha256(data).digest() + data)
        temporary.replace(path)
    return data


def validate_pointer(data, weight):
    lines = data.decode('ascii').splitlines()
    if f"oid sha256:{weight['sha256']}" not in lines or f"size {weight['size']}" not in lines:
        raise ValueError(f"模型清单与上游不一致：{weight['name']}")


# Pin the small files as well as the model pointers when using a mirror.
SUPPORT_SHA256 = {
    'config.json': 'b0253ea6c0d3bea6b1e19e91a02acfd3b53f4467362efcb5a3e6b16c9b3a9b7e',
    'tokenizer.json': '297b13372ac43916285644fb9687add3cc62ee2a1adb60da3dc25cc94c1871fd',
    'vocabulary.json': 'c69260f2ab26d659b7c398f9a2b2b48ed0df16c3b47d7326782fd9cba71690c1',
}


def validate_support(data, name):
    if hashlib.sha256(data).hexdigest() != SUPPORT_SHA256[name]:
        raise ValueError(f'模型配置文件 SHA-256 不匹配：{name}')
    json.loads(data)


def https_directory(key, default=''):
    base = os.environ.get(key, '').strip() or default
    if base:
        parsed = urlsplit(base)
        if (parsed.scheme != 'https' or not parsed.hostname or parsed.username is not None
                or parsed.password is not None or parsed.query or parsed.fragment):
            raise ValueError(f'{key} 必须是无凭据的 HTTPS 目录地址')
    return base.rstrip('/')


def fetch_support():
    sys.path.insert(0, str(WORKER))
    from model_setup import PACK, SUPPORT
    item = PACK[0]
    support = WORKER / 'whisper'
    support.mkdir(exist_ok=True)
    mirror = support / 'mirror.txt'
    endpoint = https_directory('HF_ENDPOINT', 'https://hf-mirror.com')
    base = https_directory('MODEL_CDN')
    if base:
        mirror.write_text(base, encoding='utf8')
    else:
        mirror.unlink(missing_ok=True)
    for weight in PACK:
        pointer = f"{weight['repo']}/raw/{weight['revision']}/{weight['name']}"
        support_file(f"{endpoint}/{pointer}", lambda data: validate_pointer(data, weight), pointer)
    for name in SUPPORT:
        if name == 'preprocessor_config.json':
            shutil.copyfile(WORKER / name, support / name)
            continue
        output = support / name
        if output.is_file() and file_digest(output) == SUPPORT_SHA256[name]:
            continue
        resource = f"{item['repo']}/resolve/{item['revision']}/{name}"
        data = support_file(f"{endpoint}/{resource}", lambda data: validate_support(data, name), resource)
        output.write_bytes(data)


def package_ffmpeg(dist, target, engine, *, quick=False):
    import imageio_ffmpeg
    binary = Path(imageio_ffmpeg.get_ffmpeg_exe()).resolve()
    if binary.parent != Path(imageio_ffmpeg.__file__).resolve().parent / 'binaries':
        raise RuntimeError('未找到适用于当前平台的内置 FFmpeg，不能打包系统程序')
    ffmpeg = dist / f'ffmpeg-{target}'
    if not ffmpeg.is_file() or not os.access(ffmpeg, os.X_OK) or file_digest(binary) != file_digest(ffmpeg):
        shutil.copy(binary, ffmpeg)
    elif quick:
        print('FFmpeg 与上次验证的构建环境一致，快速模式跳过重复转码测试。', flush=True)
        return
    import av
    with tempfile.TemporaryDirectory(dir=CACHE) as temporary:
        source = Path(temporary) / 'sample.webm'
        subprocess.run([ffmpeg, '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=s=160x90:d=1',
                        '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo', '-t', '1',
                        '-c:v', 'libvpx-vp9', '-c:a', 'libopus', source], check=True, timeout=60)
        subprocess.run([engine, '--portable', '--playback', '--input', source, '--directory', temporary,
                        '--ffmpeg', ffmpeg], cwd=CACHE, check=True, timeout=120)
        with av.open(str(Path(temporary) / 'preview.mp4')) as result:
            if not {'h264', 'aac'}.issubset({stream.codec_context.name for stream in result.streams}):
                raise RuntimeError('WebM 兼容播放自检失败')


def file_digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def engine_inputs(target):
    sources = [Path(__file__), ROOT / 'scripts' / 'build-desktop.mjs']
    sources.extend(path for path in WORKER.iterdir() if path.suffix in {'.py', '.json', '.swift', '.txt'})
    return {
        'target': target,
        'python': sys.version,
        'packages': sorted(f"{dist.name}=={dist.version}" for dist in importlib.metadata.distributions()),
        'files': {path.name: file_digest(path) for path in sources},
        'options': {key: os.getenv(key, '') for key in (
            'PLAYER_MLX', 'APPLE_SIGNING_IDENTITY', 'MACOSX_DEPLOYMENT_TARGET', 'CMAKE_ARGS', 'MODEL_CDN'
        )},
    }


def reusable_engine(executable, manifest, inputs):
    if not executable.is_file() or not os.access(executable, os.X_OK):
        return False
    try:
        previous = json.loads(manifest.read_text(encoding='utf8'))
        return (isinstance(previous, dict) and previous.get('inputs') == inputs
                and previous.get('sha256') == file_digest(executable))
    except (OSError, ValueError):
        return False


def main():
    target = TARGETS.get((sys.platform, platform.machine().lower()))
    if not target or sys.version_info[:2] != (3, 11) or sys.maxsize < 2**32:
        raise SystemExit('请使用目标平台的 64 位 Python 3.11（macOS Intel / Apple Silicon）')
    os.chdir(ROOT)
    CACHE.mkdir(exist_ok=True)
    binary = 'learning-engine-' + target
    dist = ROOT / 'src-tauri' / 'binaries'
    executable = dist / binary
    manifest = CACHE / (binary + '.json')
    inputs = engine_inputs(target)
    reuse = reusable_engine(executable, manifest, inputs)
    if reuse:
        print('复用已校验的 AI 引擎，跳过 PyInstaller。', flush=True)
    else:
        fetch_support()
        build_executable(dist, binary)
    quick = reuse and '--fast' in sys.argv
    if not quick:
        print('执行 AI 引擎自检…', flush=True)
        subprocess.run([str(executable), '--self-check'], cwd=CACHE, check=True, timeout=120)
    package_ffmpeg(dist, target, executable, quick=quick)
    if not reuse:
        manifest.write_text(json.dumps({'inputs': inputs, 'sha256': file_digest(executable)}), encoding='utf8')


def fetch_sound_classifier():
    # The worker reads this file only from its bundled whisper directory.
    # A verified local copy also supports disconnected rebuilds.
    from sound_filter import RESOURCE, SHA256, SIZE, validate
    output = WORKER / 'whisper' / 'yamnet.onnx'
    if output.is_file() and output.stat().st_size == SIZE and file_digest(output) == SHA256:
        return
    endpoint = https_directory('HF_ENDPOINT', 'https://hf-mirror.com')
    print('准备内置 YAMNet 音频分类模型…', flush=True)
    data = support_file(f'{endpoint}/{RESOURCE}', validate, RESOURCE, limit=SIZE + 1)
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_bytes(data)


def build_executable(dist, binary):
    fetch_sound_classifier()
    command = [sys.executable, '-m', 'PyInstaller', '--onefile', '--noconfirm', '--clean', '--noupx',
               '--name', binary, '--specpath', str(CACHE), '--workpath', str(CACHE / 'work'),
               '--distpath', str(dist), '--add-data', f'{WORKER / "model-pack.json"}:.',
               '--add-data', f'{WORKER / "whisper"}:whisper',
               '--add-data', f'{ROOT / "licenses" / "YAMNet.txt"}:licenses',
               '--copy-metadata', 'faster-whisper', '--copy-metadata', 'huggingface-hub']
    # The player calls a separate ffmpeg binary. Avoid bundling its Python
    # package and optional training, testing and plotting dependencies.
    for name in ('imageio_ffmpeg', 'onnxruntime.tools', 'onnxruntime.quantization',
                 'onnxruntime.transformers', 'onnxruntime.training', 'pytest', 'matplotlib', 'tkinter'):
        command.extend(['--exclude-module', name])
    identity = os.environ.get('APPLE_SIGNING_IDENTITY', '').strip()
    if sys.platform == 'darwin' and identity and identity != '-':
        command.extend(['--codesign-identity', identity])
    modules = ['faster_whisper', 'ctranslate2', 'av', 'llama_cpp', 'certifi']
    command.extend(['--collect-binaries', 'onnxruntime', '--copy-metadata', 'onnxruntime'])
    if os.environ.get('PLAYER_MLX') == '1':
        modules.extend(['mlx', 'mlx_whisper', 'tiktoken', 'tiktoken_ext'])
    for module in modules:
        command.extend(['--collect-all', module])
    subprocess.run([*command, str(WORKER / 'pipeline.py')], check=True)


if __name__ == '__main__':
    main()

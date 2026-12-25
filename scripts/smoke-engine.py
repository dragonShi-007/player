from pathlib import Path
import json
import subprocess
import tempfile


root = Path(__file__).resolve().parents[1]
engine, = (root / 'src-tauri' / 'binaries').glob('learning-engine-*')
models = root / 'offline-models'
subprocess.run([engine, '--install', 'official', '--directory', models], check=True)
with tempfile.TemporaryDirectory(prefix='双语 播放器 ') as folder:
    directory = Path(folder)
    subprocess.run([engine, '--install', 'offline', '--offline-dir', models, '--directory', directory], check=True)
    request = {
        'messages': [{'role': 'user', 'content': 'Translate hello into Chinese. Return JSON with key zh.'}],
        'options': {'temperature': 0, 'num_predict': 80},
        'format': {'type': 'object', 'properties': {'zh': {'type': 'string'}}, 'required': ['zh']}
    }
    (directory / 'request.json').write_text(json.dumps(request), encoding='utf8')
    subprocess.run([engine, '--lesson', '--directory', directory, '--gguf', next(directory.glob('*.gguf'))], check=True)
    if not json.loads((directory / 'lesson.json').read_text(encoding='utf8'))['zh'].strip():
        raise ValueError('翻译自检失败')

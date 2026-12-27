import json
from pathlib import Path
import sys


def probe(source, *, playback=False):
    import av
    with av.open(str(source), options={'protocol_whitelist': 'file,pipe'}) as container:
        streams = []
        for stream in container.streams:
            entry = {'codec_type': stream.type}
            if playback and stream.type in ('audio', 'video'):
                codec = stream.codec_context
                entry['codec_name'] = getattr(codec, 'name', None)
                entry['index'] = stream.index
                entry['tags'] = dict(stream.metadata or {})
                if stream.type == 'video':
                    entry['pix_fmt'] = getattr(codec, 'pix_fmt', None)
                else:
                    entry['channels'] = getattr(codec, 'channels', None)
            streams.append(entry)
        duration = (container.duration or 0) / av.time_base
        return {'streams': streams, 'format': {'duration': duration, 'format_name': container.format.name}}


class LocalChat:
    def __init__(self, path):
        if not Path(path).is_file():
            raise ValueError('缺少翻译模型，请重新安装本地 AI')
        self.path = path
        self.engine = None

    def __call__(self, body):
        if self.engine is None:
            from llama_cpp import Llama
            self.engine = Llama(model_path=self.path, n_ctx=8192,
                                n_gpu_layers=-1 if sys.platform == 'darwin' else 0, verbose=False)
        result = self.engine.create_chat_completion(
            messages=body['messages'], temperature=body['options']['temperature'],
            max_tokens=min(body['options']['num_predict'], 2048),
            response_format={'type': 'json_object', 'schema': body['format']})
        choice = result['choices'][0]
        return {'message': choice['message'], 'done_reason': choice['finish_reason']}


def lesson(directory, model):
    request = json.loads((directory / 'request.json').read_text(encoding='utf8'))
    response = LocalChat(model)(request)
    (directory / 'lesson.json').write_text(response['message']['content'], encoding='utf8')


def self_check():
    import av
    import certifi
    import faster_whisper
    import llama_cpp
    from faster_whisper.vad import get_vad_model
    from model_setup import PACK, SUPPORT
    if not all((Path(__file__).with_name('whisper') / name).is_file() for name in SUPPORT):
        raise ValueError('缺少内置语音配置')
    if not Path(certifi.where()).is_file() or not PACK:
        raise ValueError('缺少下载证书或模型清单')
    get_vad_model()
    print(json.dumps({'ready': True, 'av': av.__version__, 'whisper': faster_whisper.__version__,
                      'llama': llama_cpp.__version__}))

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
                    if stream.start_time is not None and stream.time_base is not None:
                        entry['start_time'] = float(stream.start_time * stream.time_base)
            streams.append(entry)
        duration = (container.duration or 0) / av.time_base
        return {'streams': streams, 'format': {'duration': duration, 'format_name': container.format.name,
                                                'start_time': (container.start_time or 0) / av.time_base}}


def decode_track(source, index):
    """按音轨序号（不含视频和字幕流）解码，不创建临时媒体文件。"""
    import av
    import numpy as np
    from array import array

    resampler = av.AudioResampler(format='fltp', layout='mono', rate=16000)
    samples = array('f')
    with av.open(str(source), options={'protocol_whitelist': 'file,pipe'}) as container:
        for frame in container.decode(audio=index):
            frame.pts = None
            for output in resampler.resample(frame):
                samples.frombytes(output.to_ndarray().tobytes())
        for output in resampler.resample(None):
            samples.frombytes(output.to_ndarray().tobytes())
    if not samples:
        raise ValueError('所选音轨没有可识别的音频，请切换音轨')
    return np.frombuffer(samples, dtype=np.float32)


def load_translator(path, context):
    from llama_cpp import Llama
    options = dict(model_path=str(path), n_ctx=context, verbose=False)
    if sys.platform == 'darwin':
        try:
            return Llama(**options, n_gpu_layers=-1)
        except (ValueError, RuntimeError, MemoryError, OSError):
            # Metal 设备不可用或显存分配失败时，只回退一次，后续各句复用 CPU 实例。
            print('Metal 加载失败，正在尝试 CPU 推理', file=sys.stderr, flush=True)
    return Llama(**options, n_gpu_layers=0)


class LocalChat:
    def __init__(self, path):
        if not Path(path).is_file():
            raise ValueError('缺少翻译模型，请重新安装本地 AI')
        self.path = path
        self.engine = None

    def __call__(self, body):
        if self.engine is None:
            self.engine = load_translator(self.path, 8192)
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
    from faster_whisper.feature_extractor import FeatureExtractor
    from model_setup import PACK, SUPPORT, whisper_test_features
    support = Path(__file__).with_name('whisper')
    if not all((support / name).is_file() for name in SUPPORT):
        raise ValueError('缺少内置语音配置')
    config = json.loads((support / 'preprocessor_config.json').read_text(encoding='utf8'))
    whisper_test_features(FeatureExtractor(**config))
    if not Path(certifi.where()).is_file() or not PACK:
        raise ValueError('缺少下载证书或模型清单')
    get_vad_model()
    print(json.dumps({'ready': True, 'av': av.__version__, 'whisper': faster_whisper.__version__,
                      'llama': llama_cpp.__version__}))

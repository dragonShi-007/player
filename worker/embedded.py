import json
import os
from contextlib import closing
from pathlib import Path
import sys


def probe(source, *, playback=False):
    import av
    with av.open(str(source), options={'protocol_whitelist': 'file,pipe'}) as container:
        streams = []
        for stream in container.streams:
            entry = {'codec_type': stream.type}
            if stream.type == 'subtitle':
                entry['codec_name'] = getattr(stream.codec_context, 'name', None)
                entry['tags'] = dict(stream.metadata or {})
            elif playback and stream.type in ('audio', 'video'):
                codec = stream.codec_context
                entry['codec_name'] = getattr(codec, 'name', None)
                entry['index'] = stream.index
                entry['tags'] = dict(stream.metadata or {})
                if stream.type == 'video':
                    disposition = getattr(stream, 'disposition', None)
                    if getattr(disposition, 'value', 0) & 0x400:  # AV_DISPOSITION_ATTACHED_PIC
                        entry['disposition'] = {'attached_pic': 1}
                    entry['avg_frame_rate'] = str(stream.average_rate or '')
                    entry['pix_fmt'] = getattr(codec, 'pix_fmt', None)
                    entry['color_transfer'] = {16: 'smpte2084', 18: 'arib-std-b67'}.get(getattr(codec, 'color_trc', None), '')
                else:
                    entry['channels'] = getattr(codec, 'channels', None)
                    if stream.start_time is not None and stream.time_base is not None:
                        entry['start_time'] = float(stream.start_time * stream.time_base)
            streams.append(entry)
        duration = (container.duration or 0) / av.time_base
        return {'streams': streams, 'format': {'duration': duration, 'bit_rate': container.bit_rate, 'format_name': container.format.name,
                                                'start_time': (container.start_time or 0) / av.time_base}}


def iter_track(source, index):
    """Yield mono frames without materializing a full-length PCM track."""
    import av
    resampler = av.AudioResampler(format='fltp', layout='mono', rate=16000, frame_size=16000)
    with av.open(str(source), options={'protocol_whitelist': 'file,pipe'}) as container:
        for frame in container.decode(audio=index):
            frame.pts = None
            for output in resampler.resample(frame):
                yield output.to_ndarray()[0]
        for output in resampler.resample(None):
            yield output.to_ndarray()[0]


def decode_track(source, index):
    """按音轨序号（不含视频和字幕流）解码，不创建临时媒体文件。"""
    return collect_track(iter_track(source, index))


def collect_track(frames):
    import numpy as np
    from array import array
    samples = array('f')
    for frame in frames:
        samples.frombytes(frame.tobytes())
    if not samples:
        raise ValueError('所选音轨没有可识别的音频，请切换音轨')
    return np.frombuffer(samples, dtype=np.float32)


def load_translator(path, context, plan=None):
    import llama_cpp
    options = dict(model_path=str(path), n_ctx=context, verbose=False)
    if plan and plan.get('threads'):
        options.update(n_threads=plan['threads'], n_threads_batch=plan['threads'],
                       n_batch=plan['batch'], n_ubatch=plan['batch'])
    metal = sys.platform == 'darwin' and not (plan or {}).get('translationCpuOnly')
    require_metal = (plan or {}).get('requireMetal', False)
    if metal:
        supports_offload = getattr(llama_cpp, 'llama_supports_gpu_offload', None)
        metal = supports_offload() if supports_offload else not require_metal
    if require_metal and not metal:
        raise RuntimeError('并行翻译需要 Metal')
    if metal:
        try:
            engine = llama_cpp.Llama(**options, n_gpu_layers=-1)
            if plan is not None:
                plan['translationDevice'] = 'Metal'
            return engine
        except (ValueError, RuntimeError, MemoryError, OSError):
            if require_metal:
                raise
            # Metal 设备不可用或显存分配失败时，只回退一次，后续各句复用 CPU 实例。
            print('Metal 加载失败，正在尝试 CPU 推理', file=sys.stderr, flush=True)
    engine = llama_cpp.Llama(**options, n_gpu_layers=0)
    if plan is not None:
        plan['translationDevice'] = 'CPU'
    return engine


class LocalChat:
    def __init__(self, path, plan=None):
        if not Path(path).is_file():
            raise ValueError('缺少翻译模型，请重新安装本地 AI')
        self.path = path
        self.plan = plan or {}
        self.engine = None

    def close(self):
        if self.engine is not None:
            self.engine.close()
            self.engine = None

    def __call__(self, body):
        if self.engine is None:
            self.engine = load_translator(self.path, 8192, self.plan)
        result = self.engine.create_chat_completion(
            messages=body['messages'], temperature=body['options']['temperature'],
            max_tokens=min(body['options']['num_predict'], 2048),
            response_format={'type': 'json_object', 'schema': body['format']})
        choice = result['choices'][0]
        return {'message': choice['message'], 'done_reason': choice['finish_reason']}


def lesson(directory, model, plan=None):
    request = json.loads((directory / 'request.json').read_text(encoding='utf8'))
    with closing(LocalChat(model, plan)) as chat:
        response = chat(request)
    (directory / 'lesson.json').write_text(response['message']['content'], encoding='utf8')


def self_check():
    if os.environ.get('PLAYER_MLX') == '1':
        import mlx.core as mx
        import mlx_whisper
        from mlx_whisper.tokenizer import get_tokenizer
        get_tokenizer(True, language='en', task='transcribe')
        mx.eval(mx.ones((2, 2)) + 1)
    import av
    import certifi
    import faster_whisper
    import llama_cpp
    from sound_filter import load as load_sound_filter
    from faster_whisper.feature_extractor import FeatureExtractor
    from model_setup import PACK, SUPPORT, whisper_test_features
    support = Path(__file__).with_name('whisper')
    if not all((support / name).is_file() for name in SUPPORT):
        raise ValueError('缺少内置语音配置')
    config = json.loads((support / 'preprocessor_config.json').read_text(encoding='utf8'))
    whisper_test_features(FeatureExtractor(**config))
    if not Path(certifi.where()).is_file() or not PACK:
        raise ValueError('缺少下载证书或模型清单')
    import numpy as np
    _, classifier = load_sound_filter()
    scores, = classifier.run(['output_0'], {'waveform': np.zeros(16000, dtype=np.float32)})
    if scores.shape != (2, 521) or not np.isfinite(scores).all() or scores[0, 494] < .9:
        raise ValueError('内置 YAMNet 音频分类自检失败')
    print(json.dumps({'ready': True, 'av': av.__version__, 'whisper': faster_whisper.__version__,
                      'llama': llama_cpp.__version__}))

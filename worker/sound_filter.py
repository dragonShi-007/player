"""Conservative, local video classification. Never splice or retime the PCM."""
import hashlib
from pathlib import Path


MODEL = Path(__file__).with_name('whisper') / 'yamnet.onnx'
RESOURCE = 'audiomagic/yamnet-onnx/resolve/f25b741c2f0bdc6d7e6db24b5fddda23347dbafd/yamnet.onnx'
SIZE = 16093355
SHA256 = 'd3835ffbbd4a1bb3e777f0ca217b5007907f5171dd5d17c4236b95b2af8f908e'
VERSION = 'yamnet-v1'
RATE = 16000
PATCH = 15600  # 96 mel frames including the final 25 ms STFT window
HOP = 7680

# Indices in the pinned yamnet_class_map.csv. Protect speech, narration,
# shouts, whispers, singing/rap and crowds even if another sound scores higher.
VOICE = (*range(11), 12, *range(24, 32), *range(63, 67))
# Screams, laughter, sobs, sighs, groans and breathing/coughs.
VOCAL_SOUNDS = (11, *range(13, 24), *range(33, 46))
# Clapping, applause, music, rain/water, static and noise.
BACKGROUND = (56, 58, 62, 132, *range(282, 290), 507, 509, 514, 515)
NON_DIALOGUE = VOCAL_SOUNDS + BACKGROUND


def validate(data):
    if len(data) != SIZE or hashlib.sha256(data).hexdigest() != SHA256:
        raise ValueError('YAMNet 音频分类模型校验失败')


def load(path=MODEL):
    import onnxruntime as ort
    from faster_whisper.vad import get_vad_model

    if path.stat().st_size != SIZE:
        raise ValueError('YAMNet 文件大小异常')
    data = path.read_bytes()
    validate(data)
    options = ort.SessionOptions()
    options.intra_op_num_threads = options.inter_op_num_threads = 1
    options.enable_cpu_mem_arena = False
    model = ort.InferenceSession(data, sess_options=options, providers=['CPUExecutionProvider'])
    return get_vad_model(), model


def _vad_scores(audio, vad):
    import numpy as np

    # Silero writes into the final context block. Pad into a private buffer
    # even when the source length is already a multiple of 512.
    padded = np.pad(audio, (0, -len(audio) % 512))
    scores = vad(padded)
    if (scores.shape != (len(padded) // 512,) or not np.isfinite(scores).all()
            or scores.min() < 0 or scores.max() > 1):
        raise ValueError('无效的语音活动检测结果')
    return scores


def _reduce_background(audio):
    """Second opinion only: attenuate steady noise to expose a buried word."""
    import numpy as np

    hop = 256
    window = np.sqrt(np.hanning(2 * hop))
    padded = np.pad(audio, (hop, 2 * hop - len(audio) % hop))
    frames = np.lib.stride_tricks.sliding_window_view(padded, 2 * hop)[::hop]
    spectrum = np.fft.rfft(frames * window)
    power = np.abs(spectrum) ** 2
    # Use each frequency's median power as an estimate of the background.
    spectrum *= (power / (power + np.median(power, axis=0) + 1e-12)) ** 3
    frames = np.fft.irfft(spectrum) * window
    result = (frames[:-1, hop:] + frames[1:, :hop]).reshape(-1)[:len(audio)]
    result *= .7 / max(1e-6, float(np.max(np.abs(result))))
    return result.astype(np.float32)


def non_dialogue(samples, vad, model):
    """A single possible word vetoes skipping the entire recognition window."""
    import numpy as np

    # Keep short answers and clipped tails. Never amplify near-silence into
    # noise. Raise quiet voices for detection only, leaving Whisper input intact.
    if len(samples) < PATCH + HOP or not np.isfinite(samples).all():
        return False
    peak = float(np.max(np.abs(samples)))
    if peak < 0.001:
        return False
    audio = samples * min(10., .1 / peak) if peak < .1 else samples
    prob = _vad_scores(samples, vad)
    if prob.max() >= .45:
        return False
    # Protect sustained weak speech too (three consecutive 32 ms blocks).
    weak = prob >= .25
    if (weak[:-2] & weak[1:-1] & weak[2:]).any():
        return False

    scores = model.run(['output_0'], {'waveform': audio})[0]
    frames = 1 + (len(audio) - PATCH + HOP - 1) // HOP
    if (scores.shape != (frames, 521) or not np.isfinite(scores).all()
            or scores.min() < 0 or scores.max() > 1):
        raise ValueError('无效的音频分类结果')
    if scores[:, VOICE].max() >= .10:
        return False
    # A short sound can straddle two patches. Require a strong detection
    # and account for every audible sample, not a majority vote over time.
    events = scores[:, NON_DIALOGUE].max(axis=1)
    if events.max() < .60:
        return False
    covered = np.zeros(len(audio), dtype=bool)
    for i in np.flatnonzero(events >= .25):
        covered[i * HOP:i * HOP + PATCH] = True
    if (np.abs(audio[~covered]) > .0005).any():
        return False
    # Only candidates for removal pay for this check. Whisper always receives
    # the untouched original, including any quiet speech rescued here.
    # A continuous background can mask a very short answer. Require even
    # less evidence of voice in this case to keep the whole window.
    sustained = (scores[:, BACKGROUND].max(axis=1) >= .25).mean() >= .5
    threshold = .15 if sustained else .25
    return bool(_vad_scores(_reduce_background(audio), vad).max() < threshold)


class SoundFilter:
    def __init__(self, plan, report):
        self.plan = plan
        self.report = report
        self.kept = False
        self.plan['skippedSeconds'] = 0.
        try:
            self.models = load()
            self.plan['soundFilterStatus'] = 'active'
        except Exception:
            self.fallback(0)

    def fallback(self, offset):
        self.models = None
        self.kept = True
        self.plan['soundFilterStatus'] = 'fallback'
        self.report(offset)

    @property
    def all_skipped(self):
        return not self.kept and self.plan['skippedSeconds'] > 0

    def skip(self, offset, samples):
        if self.models is None:
            return False
        try:
            skip = non_dialogue(samples, *self.models)
        except Exception:
            # ONNX provider errors are not all subclasses of RuntimeError.
            self.fallback(offset)
            return False
        if skip:
            seconds = len(samples) / RATE
            self.plan['skippedSeconds'] += seconds
            self.report(offset + seconds)
        else:
            self.kept = True
        return skip

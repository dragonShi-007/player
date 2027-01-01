"""Local video sound classification. Never splice or retime the PCM."""
import hashlib
from pathlib import Path


MODEL = Path(__file__).with_name('whisper') / 'yamnet.onnx'
RESOURCE = 'audiomagic/yamnet-onnx/resolve/f25b741c2f0bdc6d7e6db24b5fddda23347dbafd/yamnet.onnx'
SIZE = 16093355
SHA256 = 'd3835ffbbd4a1bb3e777f0ca217b5007907f5171dd5d17c4236b95b2af8f908e'
VERSION = 'yamnet-v2'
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


def _sustained_speech(prob, blocks):
    """Look for consecutive 32 ms blocks of even weak speech."""
    import numpy as np

    return np.lib.stride_tricks.sliding_window_view(prob >= .25, blocks).all(axis=1).any()


def non_dialogue(samples, vad, model):
    """Skip a whole recognition window only when its audible events are known."""
    import numpy as np

    # Keep short answers and clipped tails. Never amplify near-silence into
    # noise. Raise quiet voices for detection only, leaving Whisper input intact.
    if len(samples) < PATCH + HOP or not np.isfinite(samples).all():
        return False
    peak = float(np.max(np.abs(samples)))
    if peak < 0.001:
        return False
    prob = _vad_scores(samples, vad)
    if prob.max() >= .75 or _sustained_speech(prob, 6):
        return False

    audio = samples * min(10., .1 / peak) if peak < .1 else samples
    scores = model.run(['output_0'], {'waveform': audio})[0]
    frames = 1 + (len(audio) - PATCH + HOP - 1) // HOP
    if (scores.shape != (frames, 521) or not np.isfinite(scores).all()
            or scores.min() < 0 or scores.max() > 1):
        raise ValueError('无效的音频分类结果')
    # A sigh or cough often triggers a brief VAD spike. Tolerate that only
    # with positive vocal-event evidence, never over a continuous background.
    background = scores[:, BACKGROUND].max(axis=1)
    sustained = (background >= .25).mean() >= .5
    vocal = scores[:, VOCAL_SOUNDS].max(axis=1)
    vocal_event = not sustained and vocal.max() >= .50
    if scores[:, VOICE].max() >= (.30 if vocal_event else .10):
        return False
    if not vocal_event and (prob.max() >= .45 or _sustained_speech(prob, 3)):
        return False

    # Let weaker overlapping patches cover the edges of a confirmed event.
    # Keep any unclassified audible tail, even in a long window.
    events = np.maximum(vocal, background)
    if events.max() < .50:
        return False
    covered = np.zeros(len(audio), dtype=bool)
    for i in np.flatnonzero(events >= (.08 if vocal_event else .25)):
        covered[i * HOP:i * HOP + PATCH] = True
    quiet = max(.001, peak * .01) if vocal_event else .0005
    if (np.abs(audio[~covered]) > quiet).any():
        return False
    # Two matching VAD hits before and after noise reduction can expose a
    # masked short reply. An isolated spike alone is common in non-speech.
    clean = _vad_scores(_reduce_background(audio), vad)
    if vocal_event:
        matched = np.count_nonzero((prob >= .20) & (clean >= .20))
        return bool(matched < 2 and clean.max() < .50 and not _sustained_speech(clean, 6))
    return bool(clean.max() < (.15 if sustained else .25))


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

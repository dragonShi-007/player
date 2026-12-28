"""UVR-MDX-NET-Voc_FT preprocessing for Whisper. No playback or stem files."""
from array import array
from itertools import chain
import os

import av
import numpy as np
import onnxruntime as ort

from model_setup import VOCALS, verified


# UVR Vocal FT takes stereo complex spectra, 256 frames at a time.
RATE = 44100
FFT = 7680
HOP = 1024
BINS = 3072
FRAMES = 256
BLOCK = HOP * (FRAMES - 1)
MARGIN = 16 * HOP
STEP = BLOCK - 2 * MARGIN
WINDOW = np.hanning(FFT + 1)[:-1].astype(np.float32)


def _infer(session, stereo):
    padded = np.pad(stereo, ((0, 0), (FFT // 2, FFT // 2)), mode='reflect')
    frames = np.lib.stride_tricks.sliding_window_view(padded, FFT, axis=1)[:, ::HOP]
    spectrum = np.fft.rfft(frames * WINDOW, axis=-1)[:, :, :BINS]
    # Channel order is L real, L imaginary, R real, R imaginary.
    features = np.empty((1, 4, BINS, FRAMES), dtype=np.float32)
    features[0, ::2] = spectrum.real.transpose(0, 2, 1)
    features[0, 1::2] = spectrum.imag.transpose(0, 2, 1)
    features[:, :, :3] = 0
    del spectrum
    result = session.run(['output'], {'input': features})[0][0]
    # Downmix the two estimated stems before the inverse transform.
    real, imag = (result[:2] + result[2:]) * (0.5 * 1.021)
    waveform = np.fft.irfft((real + 1j * imag).T, n=FFT, axis=-1) * WINDOW
    output = np.zeros(BLOCK + FFT, dtype=np.float32)
    weight = np.zeros_like(output)
    squared = WINDOW ** 2
    for i, frame in enumerate(waveform):
        start = i * HOP
        output[start:start + FFT] += frame
        weight[start:start + FFT] += squared
    region = slice(FFT // 2 + MARGIN, FFT // 2 + MARGIN + STEP)
    return output[region] / weight[region]


def _blocks(source, track):
    """Retain context on both sides. Only pad the final incomplete block."""
    decoder = av.AudioResampler(format='fltp', layout='stereo', rate=RATE)
    block = np.zeros((2, BLOCK), dtype=np.float32)
    filled = MARGIN
    with av.open(str(source), options={'protocol_whitelist': 'file,pipe'}) as container:
        for frame in chain(container.decode(audio=track), [None]):
            if frame is not None:
                frame.pts = None
            for chunk in decoder.resample(frame):
                data = chunk.to_ndarray()
                while data.shape[1]:
                    count = min(BLOCK - filled, data.shape[1])
                    block[:, filled:filled + count] = data[:, :count]
                    data = data[:, count:]
                    filled += count
                    if filled == BLOCK:
                        yield block, STEP
                        block[:, :2 * MARGIN] = block[:, STEP:]
                        filled = 2 * MARGIN
    while filled > MARGIN:
        block[:, filled:] = 0
        yield block, min(STEP, filled - MARGIN)
        block[:, :2 * MARGIN] = block[:, STEP:]
        filled -= STEP


def session_for(model, options, coreml):
    providers = ['CPUExecutionProvider']
    if coreml:
        providers.insert(0, 'CoreMLExecutionProvider')
    return ort.InferenceSession(str(model), sess_options=options, providers=providers)


def vocal_blocks(source, track, model, options, plan):
    coreml = False
    if plan.get('appleSilicon') and not plan.get('cpuOnly'):
        try:
            if 'CoreMLExecutionProvider' in ort.get_available_providers():
                session = session_for(model, options, True)
                coreml = 'CoreMLExecutionProvider' in session.get_providers()
        except Exception:
            # Provider registration can fail on older macOS/ORT builds.
            coreml = False
    if not coreml:
        session = session_for(model, options, False)
    plan['vocalDevice'] = 'Core ML + CPU' if coreml else 'CPU'
    for block, length in _blocks(source, track):
        # A graph may compile successfully but reject a later block. Retry
        # exactly that input, before the resampler or progress is advanced.
        if coreml:
            try:
                mono = _infer(session, block)[:length]
                if not np.isfinite(mono).all():
                    raise ValueError('Core ML 输出异常')
            except Exception:
                coreml = False
                del session
                plan['vocalDevice'] = 'CPU'
                session = session_for(model, options, False)
        if not coreml:
            mono = _infer(session, block)[:length]
            if not np.isfinite(mono).all():
                raise ValueError('分离结果异常，请关闭人声分离后重试')
        yield mono


def separate(source, track, model, progress, plan=None):
    if not verified(model, VOCALS):
        raise ValueError('人声分离模型缺失或校验失败，请在「本地 AI」重新安装，或关闭人声分离')
    options = ort.SessionOptions()
    # Avoid retaining large intermediate tensors between blocks.
    options.enable_cpu_mem_arena = False
    options.graph_optimization_level = ort.GraphOptimizationLevel.ORT_ENABLE_EXTENDED
    options.intra_op_num_threads = max(1, min(4, (os.cpu_count() or 2) - 1))
    options.add_session_config_entry('session.intra_op.allow_spinning', '0')
    if plan is None:
        plan = {}
    if plan.get('threads'):
        options.intra_op_num_threads = min(options.intra_op_num_threads, plan['threads'])
    resampler = av.AudioResampler(format='fltp', layout='mono', rate=16000)
    samples = array('f')
    for mono in vocal_blocks(source, track, model, options, plan):
        frame = av.AudioFrame.from_ndarray(mono[None, :], format='fltp', layout='mono')
        frame.sample_rate = RATE
        for output in resampler.resample(frame):
            samples.frombytes(output.to_ndarray().tobytes())
        progress(len(samples) / 16000)
    for output in resampler.resample(None):
        samples.frombytes(output.to_ndarray().tobytes())
    if not samples:
        raise ValueError('没有可识别的音频，请检查歌曲文件')
    return np.frombuffer(samples, dtype=np.float32)

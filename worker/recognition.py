"""Local speech recognition windows for mixed-language audio and MLX."""
import re
from types import SimpleNamespace

RATE = 16000


def audio_windows(samples, mixed=True):
    """Partition mono PCM at quiet gaps, keeping all timestamps sample-relative."""
    import numpy as np
    from faster_whisper.audio import decode_audio

    if isinstance(samples, str):
        samples = decode_audio(samples, sampling_rate=RATE)
    frame = RATE // 50
    start = 0
    while start < len(samples):
        # Look at a bounded window even for an eight-hour recording.
        stop = min(len(samples), start + (18 if mixed else 28) * RATE)
        audio = samples[start:stop]
        n = len(audio) // frame
        if n >= 2:
            levels = np.sqrt(np.mean(np.square(audio[:n * frame].reshape(n, frame)), axis=1))
            quiet = levels <= max(0.0005, float(np.percentile(levels, 85)) * 0.09)
            edges = np.flatnonzero(np.diff(quiet.astype(np.int8), prepend=0, append=0))
            gaps = [(a + b) // 2 for a, b in edges.reshape(-1, 2)
                    if b - a >= 16 and a >= (100 if mixed else 850) and b < n]
            if gaps and (mixed or stop < len(samples)):
                cut = gaps[0] if mixed else gaps[-1]
                stop = start + int(cut) * frame
            elif stop < len(samples):
                # Continuous singing or speech. Cut at a local energy minimum.
                lower = n - 150
                stop = start + (lower + int(np.argmin(levels[lower:]))) * frame
        part = samples[start:stop]
        if len(part) >= frame and np.max(np.abs(part)) > 0.0001:
            yield start / RATE, part
        start = stop


def sentence_language(text, detected):
    # Keep the acoustic prediction for ambiguous Han-only Japanese and Korean.
    if re.search(r'[ぁ-ゖァ-ヺ]', text):
        return 'ja'
    if re.search(r'[가-힣]', text):
        return 'ko'
    han = re.search(r'[一-鿿]', text)
    if han and detected not in ('ja', 'ko', 'yue') and not re.search('[a-zA-Z]{3}', text):
        return 'zh'
    if not han and detected in ('zh', 'yue', 'ja', 'ko') and re.search('[a-zA-Z]{3}', text):
        return 'en'
    return detected


def shifted(segment, offset, length, language):
    def absolute(t):
        return offset + min(length, max(0, t))

    return SimpleNamespace(start=absolute(segment.start), end=absolute(segment.end),
                           text=segment.text, language=language,
                           words=[SimpleNamespace(start=absolute(w.start), end=absolute(w.end), word=w.word)
                                  for w in segment.words or []])


def mixed_segments(samples, recognizer, options):
    if len(getattr(recognizer, 'supported_languages', [])) == 1:
        raise ValueError('混合语言需要多语言 Whisper 模型，请更换语音模型或指定单一语言')
    for offset, part in audio_windows(samples):
        segments, info = recognizer.transcribe(part, language=None, **options)
        for segment in segments:
            language = sentence_language(segment.text, info.language)
            yield shifted(segment, offset, len(part) / RATE, language)

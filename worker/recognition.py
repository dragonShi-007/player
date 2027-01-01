"""Local speech recognition windows for mixed-language audio and MLX."""
import gc
import json
from pathlib import Path
import platform
import re
import sys
from types import SimpleNamespace

RATE = 16000


def audio_windows(samples, mixed=True, sound_filter=None):
    """Partition mono PCM at quiet gaps, keeping all timestamps sample-relative."""
    import numpy as np
    if isinstance(samples, str):
        from embedded import iter_track
        from functools import partial
        samples = partial(iter_track, samples, 0)
    # A fresh iterator per attempt lets a failed GPU job retry from zero.
    frames = iter(samples()) if callable(samples) else None
    if frames is not None:
        samples = np.empty(0, dtype=np.float32)
    cap = (18 if mixed else 28) * RATE
    frame = RATE // 50
    start = elapsed = 0
    while frames is not None or start < len(samples):
        if frames is not None and len(samples) - start <= cap:
            blocks = [samples[start:]]
            size = len(blocks[0])
            for block in frames:
                blocks.append(block)
                size += len(block)
                if size > cap:
                    break
            else:
                frames = None
            samples = np.concatenate(blocks)
            del blocks
            start = 0
        stop = min(len(samples), start + cap)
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
        if (len(part) >= frame and np.max(np.abs(part)) > 0.0001
                and not (sound_filter and sound_filter.skip(elapsed / RATE, part))):
            yield elapsed / RATE, part
        elapsed += stop - start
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
                           text=segment.text, language=language, avg_logprob=getattr(segment, "avg_logprob", None),
                           words=[SimpleNamespace(start=absolute(w.start), end=absolute(w.end), word=w.word)
                                  for w in segment.words or []])


def windowed_transcribe(samples, recognizer, options, requested, sound_filter):
    """Detect language per mixed window or lock auto to the first spoken window."""
    mixed = requested == 'mixed'
    if mixed and len(getattr(recognizer, 'supported_languages', [])) == 1:
        raise ValueError('混合语言需要多语言 Whisper 模型，请更换语音模型或指定单一语言')
    info = SimpleNamespace(language=requested)

    def decode():
        for offset, part in audio_windows(samples, mixed, sound_filter):
            language = None if info.language in ('mixed', 'auto') else info.language
            segments, detected = recognizer.transcribe(part, language=language, **options)
            for segment in segments:
                if info.language == 'auto':
                    info.language = detected.language
                lang = sentence_language(segment.text, detected.language) if mixed else None
                yield shifted(segment, offset, len(part) / RATE, lang)

    segments = decode()
    if requested == 'auto':
        # The journal needs the detected language before it writes the first row.
        from itertools import chain
        first = next(segments, None)
        if first is not None:
            segments = chain((first,), segments)
    return segments, info


def windows_cuda_memory():
    """Check DLLs before CTranslate2 can try to initialize a missing cuDNN."""
    import ctypes
    import os

    # On Python 3.11 shutil.which applies PATHEXT to DLL names. Search only
    # absolute PATH entries, without implicitly checking the working directory.
    search = [Path(entry) for entry in os.get_exec_path() if Path(entry).is_absolute()]

    def resolve(name):
        return next((folder / name for folder in search if (folder / name).is_file()), None)

    libraries = []
    for name in ('cublas64_12.dll', 'cudnn64_9.dll', 'cudnn_ops64_9.dll'):
        path = resolve(name)
        if not path:
            return 0
        libraries.append(ctypes.WinDLL(str(path)))
    runtime = resolve('cudart64_12.dll')
    if runtime:
        free, total = ctypes.c_size_t(), ctypes.c_size_t()
        if ctypes.WinDLL(str(runtime)).cudaMemGetInfo(ctypes.byref(free), ctypes.byref(total)) == 0:
            return free.value
    return None  # CUDA Runtime DLL is optional for the CTranslate2 wheel.


def cuda_compute_type(plan):
    try:
        import ctranslate2
        if not ctranslate2.get_cuda_device_count():
            return None
        free = windows_cuda_memory() if sys.platform == 'win32' else None
        if free is not None and free < 2 * 1024**3:
            return None
        types = ctranslate2.get_supported_compute_types('cuda')
        compact = plan.get('tier') == 'compact' or (free is not None and free < 4 * 1024**3)
        order = ('int8_float16', 'float16') if compact else ('float16', 'int8_float16')
        return next((kind for kind in order if kind in types), None)
    except (ImportError, AttributeError, OSError, RuntimeError, ValueError):
        return None


def accelerator(plan, device):
    if plan.get('cpuOnly'):
        return None
    if device == 'cuda' or (plan.get('windows') and sys.platform == 'win32'):
        return 'CUDA'
    if (plan.get('mlxModel') and sys.platform == 'darwin'
            and platform.machine().lower() in ('arm64', 'aarch64')):
        return 'MLX'
    return None


def mlx_transcribe(samples, directory, requested, sound_filter=None):
    """Decode local MLX weights only. Keep a single model across all windows."""
    path = Path(directory)
    if not path.is_absolute() or not any((path / name).is_file()
                                        for name in ('weights.safetensors', 'weights.npz')):
        raise ValueError('缺少本地 MLX Whisper 权重')
    config = json.loads((path / 'config.json').read_text(encoding='utf8'))
    if config.get('n_vocab', 0) < 51865 and requested != 'en':
        raise ValueError('需要多语言 MLX Whisper 模型')
    import mlx_whisper
    mixed = requested == 'mixed'
    info = SimpleNamespace(language=requested)

    def decode():
        for offset, part in audio_windows(samples, mixed, sound_filter):
            language = None if info.language in ('mixed', 'auto') else info.language
            result = mlx_whisper.transcribe(
                part, path_or_hf_repo=str(path), language=language, task='transcribe',
                verbose=None, word_timestamps=True, condition_on_previous_text=False)
            for row in result['segments']:
                if info.language == 'auto':
                    info.language = result['language']
                lang = sentence_language(row['text'], result['language']) if mixed else None
                segment = SimpleNamespace(start=row['start'], end=row['end'], text=row['text'], avg_logprob=row.get('avg_logprob'),
                                          words=[SimpleNamespace(**w) for w in row.get('words', [])])
                yield shifted(segment, offset, len(part) / RATE, lang)

    from itertools import chain
    segments = decode()
    first = next(segments, None)
    if first is None:
        if sound_filter and sound_filter.all_skipped:
            return iter(()), info
        raise ValueError('MLX 未识别到语音')
    return chain((first,), segments), info


def release_mlx():
    # mlx-whisper caches the model in a class attribute even after decoding ends.
    holder = getattr(sys.modules.get('mlx_whisper.transcribe'), 'ModelHolder', None)
    if holder:
        holder.model = holder.model_path = None
    gc.collect()
    mx = sys.modules.get('mlx.core')
    clear = getattr(mx, 'clear_cache', None) or getattr(getattr(mx, 'metal', None), 'clear_cache', None)
    if clear:
        clear()


def timed_sentences(segment, split=True):
    """Only split at aligned word boundaries. Keep unmatched text intact."""
    words = list(segment.words or [])
    text = segment.text
    cursor = 0
    ends = []
    for w in words:
        token = w.word.strip()
        at = text.find(token, cursor) if token else -1
        if (at < 0 or text[cursor:at].strip() or not (segment.start - .5 <= w.start < w.end <= segment.end + .5)
                or (ends and w.start < words[len(ends)-1].end)):
            yield segment
            return
        cursor = at + len(token)
        ends.append(cursor)
    if not words or text[cursor:].strip():
        yield segment
        return
    a = 0
    for i, w in enumerate(words):
        last = i + 1 == len(words)
        length = ends[i] - (ends[a-1] if a else 0)
        elapsed = w.end - words[a].start
        if not last and not (split and elapsed >= .9 and (
                words[i+1].start - w.end >= .55 or
                (length >= 12 and re.search(r'[。！？.!?]$', w.word.strip())) or
                (length >= 28 and re.search(r'[,，、;；:]$', w.word.strip())) or
                length >= 56 or elapsed >= 7)):
            continue
        yield SimpleNamespace(start=max(segment.start, words[a].start-.06),
                              end=min(segment.end, w.end+.1, words[i+1].start if not last else segment.end),
                              text=text[ends[a-1] if a else 0:ends[i]].strip(), words=words[a:i+1],
                              language=getattr(segment, 'language', None))
        a = i+1


def refine(segments, audio_only, candidates):
    for segment in segments:
        score = getattr(segment, 'avg_logprob', None)
        for line in timed_sentences(segment, not audio_only):
            if candidates is not None and score is not None and score < -.65 and len(candidates) < 96:
                candidates.append((line.start, line.end, score))
            yield line


def chorus_timing(row, result):
    # Re-anchor only when the second pass agrees on the words and stays within the line.
    if not row.get('words') or not result.words:
        return False
    a = row['words'][0]['start'] - row['start']
    return .25 <= abs(a - result.words[0].start) <= 1 and result.words[-1].end <= row['end']-row['start']


def review_vocals(rows, candidates, language, recognizer, source, track, ffmpeg, report, run_media, media_input):
    """Check uncertain lyrics and choruses on the original mix using the active recognizer."""
    from io import BytesIO
    from collections import Counter

    counts = Counter(row['text'].casefold() for row in rows)
    scores = {round(a, 3): score for a, _, score in candidates}
    chosen = []
    for i, row in enumerate(rows):
        lang = row.get('language') or language
        score = scores.get(round(row['start'], 3))
        chorus = counts[row['text'].casefold()] > 1
        if not (score is not None or chorus) or not (.5 <= row['end']-row['start'] <= 24):
            continue
        chosen.append((i, lang, score))
        if len(chosen) >= 48:
            break
    if not chosen:
        return rows
    output = list(rows)
    for i, lang, old_score in chosen:
        if lang not in recognizer.supported_languages:
            continue
        row = rows[i]
        report(i)
        data = run_media([ffmpeg, '-nostdin', '-v', 'error', '-ss', str(row['start']), *media_input(source),
                          '-t', str(row['end']-row['start']), '-map', f'0:a:{track}', '-ac', '1',
                          '-ar', '16000', '-f', 'wav', 'pipe:1'])
        decoded, _ = recognizer.transcribe(BytesIO(data), language=lang, beam_size=5, word_timestamps=True,
                                          condition_on_previous_text=False)
        results = list(decoded)
        if len(results) != 1:
            continue
        best = results[0]
        text = best.text.strip()
        if (not text or best.no_speech_prob > .35 or best.avg_logprob < max(-.55, (old_score if old_score is not None else -.5)+.15)
                or best.compression_ratio > 2.2 or len(text) > 2*len(row['text'])+6):
            continue
        # Require independent support for a chorus correction. Do not collapse repeats.
        if counts[text.casefold()] < 2 and text.casefold() != row['text'].casefold():
            continue
        if best.words and (text != row['text'] or chorus_timing(row, best)):
            output[i] = {**row, 'text':text, 'words':[
                {'text':w.word.strip(), 'start':row['start']+w.start, 'end':row['start']+w.end}
                for w in best.words]}
    return output

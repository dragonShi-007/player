"""Provider-neutral worker side of the private stdin/stdout pipe to Rust."""
import base64
import io
import json
import math
import re
import sys
from types import SimpleNamespace
import wave

from recognition import RATE, audio_windows, sentence_language, shifted


def exchange(op, **fields):
    print('@ai ' + json.dumps(dict(op=op, **fields), ensure_ascii=False), flush=True)
    line = sys.stdin.buffer.readline(5 * 1024 * 1024)
    if not line.endswith(b'\n'):
        raise RuntimeError('模型服务连接已中断')
    result = json.loads(line)
    if result.get('error'):
        # A provider failure stops the task with its checkpoint intact. Do not
        # repeat a bad key or quota failure for every sentence on the timeline.
        raise RuntimeError(result['error'])
    return result


def translate(data):
    return exchange('translation', prompt=data['messages'][-1]['content'])


def encode(samples):
    import numpy as np
    data = io.BytesIO()
    with wave.open(data, 'wb') as wav:
        wav.setparams((1, 2, RATE, 0, 'NONE', ''))
        wav.writeframes((np.clip(samples, -1, 1) * 32767).astype('<i2').tobytes())
    return base64.b64encode(data.getvalue()).decode('ascii')


def timeline(result, duration, requested):
    bailian = 'output' in result
    output = result.get('output', result)
    sentences = (output.get('sentences') or [output.get('sentence')]) if bailian else output.get('segments')
    global_words = output.get('words') or []
    text = (output.get('text') or '').strip()
    if not sentences or not sentences[0]:
        if global_words:
            sentences = [{'text': text or ''.join(w['word'] for w in global_words),
                          'start': global_words[0]['start'], 'end': global_words[-1]['end']}]
        elif text:
            raise ValueError('语音服务未返回句子时间戳，请检查所选模型')
        else:
            return

    def span(item):
        if bailian:
            start, end = item.get('begin_time'), item.get('end_time')
            if start is None or end is None:
                raise ValueError('百炼未返回完整时间戳')
            start, end = start / 1000, end / 1000
        else:
            start, end = item['start'], item['end']
        if not math.isfinite(start) or not math.isfinite(end) or start < 0 or end < start:
            raise ValueError('外部语音模型时间戳无效')
        return start, min(end, duration)

    detected = str(output.get('language', '')).lower()
    detected = {'chinese': 'zh', 'english': 'en', 'japanese': 'ja', 'korean': 'ko'}.get(detected, detected)
    if not re.fullmatch('[a-z]{2,3}', detected):
        detected = 'und'
    for sentence in sentences:
        if sentence.get('sentence_end') is False:
            raise ValueError('百炼返回了未结束的句子，请重试')
        content = (sentence.get('text') or '').strip()
        if not content:
            continue
        start, end = span(sentence)
        words = []
        for word in sentence.get('words') or global_words:
            left, right = span(word)
            token = word.get('word') or word.get('text', '')
            if token and left < end and right > start:
                words.append(SimpleNamespace(start=left, end=right, word=token))
        language = requested if requested not in ('auto', 'mixed') else sentence_language(content, detected)
        yield SimpleNamespace(start=start, end=end, text=content, words=words, language=language,
                              speaker=sentence.get('speaker_id'))


def transcribe(samples, language):
    # Non-streaming HTTP per quiet-gap window, no filename or source path.
    for offset, part in audio_windows(samples, mixed=language == 'mixed'):
        result = exchange('speech', language=language, audio=encode(part))
        length = len(part) / RATE
        for segment in timeline(result, length, language):
            item = shifted(segment, offset, length, segment.language)
            if segment.speaker is not None:
                item.text = f'[说话人 {segment.speaker}] {item.text}'
            yield item

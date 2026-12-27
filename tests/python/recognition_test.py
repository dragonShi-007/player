import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import pipeline
import recognition


class MixedSpeechTests(unittest.TestCase):
    def test_windows_reuse_one_model_and_translate_only_foreign_lines(self):
        import numpy as np
        sr = recognition.RATE
        unit = np.ones(3 * sr, dtype=np.float32) * 0.25
        gap = np.zeros(sr, dtype=np.float32)
        samples = np.concatenate([unit, gap, unit, gap, unit, gap, unit])
        parts = list(recognition.audio_windows(samples))
        self.assertEqual([t for t, _ in parts], [0, 3.5, 7.5, 11.5])
        self.assertEqual(sum(len(x) for _, x in parts), len(samples))
        languages = ['zh', 'en', 'ja', 'yue']
        texts = ['欢迎', 'Hello', '今日は', '你好']
        model = Mock(supported_languages=languages)
        model.transcribe.side_effect = [
            ([SimpleNamespace(start=0.5, end=1.5, text=text,
                              words=[SimpleNamespace(start=0.6, end=1.4, word=text)])],
             SimpleNamespace(language=lang)) for text, lang in zip(texts, languages)]
        with patch.object(pipeline, 'emit') as progress:
            segments = recognition.mixed_segments(samples, model, {'word_timestamps': True})
            rows = pipeline.recognition_rows(segments, 15, 'mixed', 10, True)
        self.assertEqual([row['language'] for row in rows], languages)
        self.assertEqual([row['start'] for row in rows], [0.5, 4, 8, 12])
        self.assertEqual(rows[2]['words'][0]['start'], 8.1)
        self.assertEqual(model.transcribe.call_count, 4)
        self.assertTrue(all(call.kwargs['language'] is None for call in model.transcribe.call_args_list))
        self.assertEqual([e.kwargs['recognition']['segment'] for e in progress.call_args_list], rows)
        prompts = []

        def translate(body):
            prompts.append(body['messages'][1]['content'])
            return {'message': {'content': json.dumps({'zh': '译文'})}}

        with tempfile.TemporaryDirectory() as folder, patch.object(pipeline, 'emit'):
            args = SimpleNamespace(transcript_only=True, translation_model='local:test', ollama_url=translate)
            output = pipeline.translate_rows(rows, 'mixed', args, folder)
            self.assertEqual(len(prompts), 2)
            self.assertIn('language is en', prompts[0])
            self.assertIn('language is ja', prompts[1])
            self.assertEqual([r['zh'] for r in output], ['欢迎', '译文', '译文', '你好'])
            saved = pipeline.read_checkpoint(Path(folder) / 'subtitle-progress.json')
            saved['segments'][2].update(zh='', translationStatus='error')
            pipeline.write_json(Path(folder) / 'subtitle-progress.json', saved)
            retried = pipeline.translate_rows(saved['segments'], 'mixed', args, folder, retry=True)
            self.assertEqual(len(prompts), 3)
            self.assertIn('language is ja', prompts[-1])
            self.assertEqual(retried, output)

    def test_mixed_chinese_does_not_require_a_translation_model(self):
        rows = [{'language': lang, 'text': '你好'} for lang in ('zh', 'yue')]
        output = pipeline.translate_rows(rows, 'mixed', SimpleNamespace(), '.')
        self.assertTrue(all(row['translationStatus'] == 'translated' and row['text'] == row['zh'] for row in output))
        self.assertEqual(recognition.sentence_language('東京', 'ja'), 'ja')
        self.assertEqual(recognition.sentence_language('歌います', 'zh'), 'ja')
        self.assertEqual(recognition.sentence_language('서울', 'zh'), 'ko')

    def test_continuous_audio_has_no_duplicate_or_missing_samples(self):
        import numpy as np
        samples = np.ones(80 * recognition.RATE + 123, dtype=np.float32)
        for mixed in (False, True):
            total = 0
            for offset, part in recognition.audio_windows(samples, mixed):
                self.assertEqual(round(offset * recognition.RATE), total)
                total += len(part)
            self.assertEqual(total, len(samples))
        self.assertEqual(list(recognition.audio_windows(np.zeros_like(samples))), [])

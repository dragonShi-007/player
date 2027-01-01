import json
from pathlib import Path
import sys
import tempfile
import threading
import time
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import embedded
from embedded import load_translator as real_loader
import pipeline


def segment(index, text='One', language='en'):
    word = SimpleNamespace(word=text, start=index, end=index + 1)
    return SimpleNamespace(start=index, end=index + 1, text=text, words=[word], language=language)


class ParallelTranslationTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        for name in ('model.bin', 'local.gguf', 'sample'):
            (self.root / name).write_bytes(b'fixture')
        self.args = SimpleNamespace(
            directory=str(self.root), input='sample', ffmpeg='ffmpeg', desktop=True, portable=True,
            transcript_only=True, prepare_only=False, audio_only=False, device='cpu', language='mixed',
            whisper_model=str(self.root), gguf=self.root / 'local.gguf', translation_model='local',
            speech_journal=self.root / 'speech.jsonl', started=time.monotonic(),
            plan=dict(parallelTranslation=True, threads=6, batch=256))
        info = dict(streams=[dict(codec_type='video'), dict(codec_type='audio')], format=dict(duration=100))
        self.enterContext(patch.object(embedded, 'probe', return_value=info))
        self.transcribe = self.enterContext(patch.object(pipeline, 'transcribe'))
        self.load = self.enterContext(patch.object(embedded, 'load_translator', side_effect=self.load_engine))
        self.emit = self.enterContext(patch.object(pipeline, 'emit', side_effect=self.record))
        self.preview = threading.Event()
        self.events = []
        self.sentences = []
        self.threads = []
        self.engines = []

    def record(self, stage, progress, detail, **extra):
        self.events.append((stage, extra))
        if stage == 'translation-preview':
            self.preview.set()

    def load_engine(self, path, context, plan):
        self.threads.append(threading.get_ident())
        plan['translationDevice'] = 'Metal' if plan.get('requireMetal') else 'CPU'
        engine = Mock()
        engine.create_chat_completion.side_effect = self.complete
        engine.close.side_effect = lambda: self.threads.append(threading.get_ident())
        self.engines.append(engine)
        return engine

    def complete(self, messages, **kwargs):
        self.threads.append(threading.get_ident())
        text = json.loads(messages[-1]['content'].splitlines()[-1])['text']
        self.sentences.append(text)
        return {'choices': [{'finish_reason': 'stop', 'message': {'content': json.dumps({'zh': '译' + text})}}]}

    def run_job(self, segments):
        self.transcribe.return_value = (segments, SimpleNamespace(language='mixed'), object())
        pipeline.process(self.args)
        return json.loads((self.root / 'transcript.json').read_text(encoding='utf8'))

    def overlap(self):
        yield segment(0)
        self.assertTrue(self.preview.wait(4), 'translation did not arrive during recognition')
        yield segment(1, '中文', 'zh')
        yield segment(2, '粵語', 'yue')
        yield segment(3, 'Two')

    def check_pipeline(self):
        result = self.run_job(self.overlap())
        self.assertEqual('lyrics' in result, self.args.audio_only)
        self.assertEqual(self.events[2][1]['recognition']['segment']['id'], 0)
        self.assertEqual(self.events[3][1]['translation']['zh'], '译One')
        self.assertEqual(self.events[4][1]['recognition']['segment']['id'], 1)
        self.assertEqual([r['zh'] for r in result['segments']], ['译One', '中文', '粵語', '译Two'])
        self.assertEqual(result['segments'][0]['words'][0]['text'], 'One')
        self.assertEqual(self.sentences, ['One', 'Two'])
        self.assertEqual(self.args.plan['translationMode'], 'parallel')
        self.assertIn('firstTranslationMs', self.args.plan)
        self.assertEqual(len(set(self.threads)), 1)
        self.assertNotIn(threading.get_ident(), self.threads)
        self.load.assert_called_once()
        self.engines[0].close.assert_called_once()

    def test_video(self):
        self.check_pipeline()

    def test_filter_toggle_invalidates_both_cached_speech_and_interrupted_journal(self):
        self.args.plan['soundFilter'] = True
        with patch('sound_filter.load', return_value=(Mock(), Mock())) as classifier:
            self.run_job([segment(0, 'First')])
            filtered_key = self.args.speech_key
            self.run_job([])
            classifier.assert_called_once()
            self.transcribe.assert_called_once()
            self.args.plan = dict(soundFilter=False)
            result = self.run_job([segment(0, 'Recovered')])
            self.assertNotEqual(filtered_key, self.args.speech_key)
            self.assertEqual([r['text'] for r in result['segments']], ['Recovered'])
            self.assertEqual(self.transcribe.call_count, 2)
            classifier.assert_called_once()

    def test_music(self):
        self.args.audio_only = True
        self.check_pipeline()

    def test_cpu_only_stays_serial(self):
        self.args.plan['cpuOnly'] = True
        self.run_job([segment(0), segment(1, 'Second')])
        self.assertFalse(self.preview.is_set())
        self.assertEqual(self.args.plan['translationMode'], 'serial')
        self.assertEqual(set(self.threads), {threading.get_ident()})

    def test_chinese_never_loads_gemma(self):
        self.run_job([segment(0, '中文', 'zh'), segment(1, '粵語', 'yue')])
        self.load.assert_not_called()
        self.assertFalse((self.root / 'translations.jsonl').exists())

    def test_video_without_dialogue_never_loads_gemma(self):
        sounds = ['(sighs)', 'AHHH!', '【ため息】', '♪', '[screaming]', '아아아!']
        result = self.run_job([segment(i, text) for i, text in enumerate(sounds)])
        self.load.assert_not_called()
        self.assertFalse((self.root / 'translations.jsonl').exists())
        self.assertEqual([r['text'] for r in result['segments']], sounds)
        self.assertTrue(all(r['nonSpeech'] and r['zh'] == '' and r['translationStatus'] == 'translated'
                            for r in result['segments']))
        self.assertEqual((self.root / 'zh.srt').read_text(), '')
        self.assertIn('AHHH!', (self.root / 'bilingual.srt').read_text())

    def test_preview_and_final_pass_filter_the_same_text_without_retiming(self):
        def segments():
            yield segment(0, 'Ahhhh!')
            yield segment(1, '[gasps] Help!')
            self.assertTrue(self.preview.wait(4))
            yield segment(2, 'うぅっ…', 'ja')
            yield segment(3, 'No!')

        result = self.run_job(segments())
        self.assertEqual(self.sentences, ['Help!', 'No!'])
        preview = next(e['translation'] for stage, e in self.events if stage == 'translation-preview')
        self.assertEqual((preview['id'], preview['zh']), (1, '译Help!'))
        row = result['segments'][1]
        self.assertEqual((row['text'], row['en'], row['start'], row['end']),
                         ('[gasps] Help!', '[gasps] Help!', 1, 2))
        self.assertEqual(row['words'][0]['text'], row['text'])
        self.assertEqual([r['zh'] for r in result['segments']], ['', '译Help!', '', '译No!'])

    def test_music_preserves_vocalizations_and_sound_labels(self):
        self.args.audio_only = True
        self.run_job([segment(0, 'Ahhhh!'), segment(1, '[laughs] Go!')])
        self.assertEqual(self.sentences, ['Ahhhh!', '[laughs] Go!'])

    def test_metal_failure_retries_after_extraction_without_losing_rows(self):
        started = threading.Event()

        def segments():
            yield segment(0)
            self.assertTrue(started.wait(4))
            yield segment(1, 'Two')

        def fail_first(path, context, plan):
            if plan.get('requireMetal'):
                started.set()
                raise MemoryError('Metal unavailable')
            self.assertIn('extracted', [stage for stage, _ in self.events])
            return self.load_engine(path, context, plan)

        self.load.side_effect = fail_first
        result = self.run_job(segments())
        self.assertEqual(self.args.plan['translationMode'], 'fallback')
        self.assertEqual(self.args.plan['translationDevice'], 'CPU')
        self.assertEqual([r['zh'] for r in result['segments']], ['译One', '译Two'])
        self.assertEqual(self.load.call_count, 2)

    def test_midstream_failure_keeps_first_translation_and_releases_metal(self):
        failed = threading.Event()
        original = self.complete

        def unstable(**kwargs):
            if self.sentences and not failed.is_set():
                failed.set()
                raise RuntimeError('device lost')
            return original(**kwargs)

        def segments():
            yield segment(0)
            self.assertTrue(self.preview.wait(4))
            yield segment(1, 'Two')
            self.assertTrue(failed.wait(4))
            yield segment(2, 'Three')

        with patch.object(self, 'complete', unstable):
            result = self.run_job(segments())
        self.assertEqual(self.args.plan['translationMode'], 'fallback')
        self.assertEqual(self.sentences, ['One', 'Two', 'Three'])
        self.assertEqual(len(self.engines), 2)
        for engine in self.engines:
            engine.close.assert_called_once()
        self.assertEqual(result['segments'][0]['zh'], '译One')

    def test_both_stages_yield_when_playback_is_stressed(self):
        (self.root / '.playing').write_bytes(b'protect')
        with patch.object(time, 'sleep') as sleep:
            self.run_job(self.overlap())
        # Four originals and two translations, including any serial tail.
        self.assertEqual([c.args for c in sleep.call_args_list], [(.85,)] * 6)

    def test_interrupted_preview_replays_complete_lines_and_resumes_serially(self):
        def interrupted():
            yield segment(0)
            self.assertTrue(self.preview.wait(4))
            raise SystemExit(130)

        with self.assertRaises(SystemExit):
            self.run_job(interrupted())
        self.engines[0].close.assert_called_once()
        self.assertFalse((self.root / 'subtitle-progress.json').exists())
        journal = self.root / 'translations.jsonl'
        with journal.open('ab') as out:
            out.write(b'["torn","\xe4')
        self.args.plan = dict(parallelTranslation=False)
        result = self.run_job([segment(0, 'Two')])
        self.assertEqual([r['zh'] for r in result['segments']], ['译One', '译Two'])
        self.assertEqual(self.sentences, ['One', 'Two'])
        self.assertEqual(len(journal.read_text(encoding='utf8').splitlines()), 2)

    def test_vocal_review_discards_superseded_translation(self):
        self.args.audio_only = self.args.enhance = True
        self.args.vocals_model = self.root / 'vocals.onnx'
        modules = {'vocals': SimpleNamespace(separate=lambda *args, **kwargs: b'voice')}

        def review(rows, *args):
            return [dict(rows[0], text='Corrected', words=[]), *rows[1:]]

        with patch.dict(sys.modules, modules), patch('recognition.review_vocals', review):
            result = self.run_job(self.overlap())
        self.assertEqual(result['segments'][0]['zh'], '译Corrected')
        stages = [s for s, _ in self.events]
        self.assertNotIn('translation-preview', stages[stages.index('recognition-reset'):])
        self.assertEqual(self.sentences.count('Two'), 1)

    def test_slow_translation_does_not_block_recognition_or_duplicate_the_tail(self):
        ready, release = threading.Event(), threading.Event()

        original = self.complete

        def slow(**kwargs):
            ready.set()
            if not release.wait(4):
                raise TimeoutError('recognition stalled')
            return original(**kwargs)

        def many():
            yield segment(0, '0')
            self.assertTrue(ready.wait(4))
            for i in range(1, 70):
                yield segment(i, str(i))
            self.assertLessEqual(len(self.args.translation_session.pending), 32)
            release.set()

        with patch.object(self, 'complete', slow):
            result = self.run_job(many())
        self.assertEqual(len(result['segments']), 70)
        self.assertEqual(self.sentences, [str(i) for i in range(70)])
        self.load.assert_called_once()

    def test_parallel_loader_never_falls_back_to_cpu_while_whisper_is_active(self):
        module = SimpleNamespace(Llama=Mock(side_effect=MemoryError), llama_supports_gpu_offload=lambda: True)
        with patch.dict(sys.modules, llama_cpp=module), patch.object(sys, 'platform', 'darwin'):
            with self.assertRaises(MemoryError):
                real_loader('model', 8192, {'requireMetal': True})
            self.assertEqual(module.Llama.call_count, 1)
            self.assertEqual(module.Llama.call_args.kwargs['n_gpu_layers'], -1)
            module.llama_supports_gpu_offload = lambda: False
            with self.assertRaises(RuntimeError):
                real_loader('model', 8192, {'requireMetal': True})
            module.Llama.assert_called_once()

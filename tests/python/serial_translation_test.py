import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
import weakref
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import pipeline
import embedded


class SerialTranslationTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve()
        model = self.root / 'local.gguf'
        model.write_bytes(b'fixture')
        self.args = SimpleNamespace(directory=tmp.name, gguf=model, translation_model='local',
                                    transcript_only=True, plan=dict(availableGiB=24, threads=6))
        self.row = dict(id=0, start=0, end=1, text='Sample', language='en')
        self.chat = self.enterContext(patch.object(embedded, 'LocalChat'))
        self.batch = self.enterContext(patch.object(
            pipeline, 'translated_batch', side_effect=lambda rows, *_: [dict(rows[0], zh='样例')]))
        self.emit = self.enterContext(patch.object(pipeline, 'emit'))

    def test_publish_original_before_loading_translation_model(self):
        events = []
        self.emit.side_effect = lambda stage, *a, **kw: events.append(stage)
        self.chat.side_effect = lambda *a: events.append('load') or self.chat.return_value
        chinese = dict(id=1, start=1, end=2, text='中文', language='zh')
        rows = pipeline.translate_rows([self.row, chinese], 'mixed', self.args, self.root)
        self.assertEqual(events[:2], ['extracted', 'load'])
        self.assertEqual([r['zh'] for r in rows], ['样例', '中文'])
        self.batch.assert_called_once()
        self.chat.return_value.close.assert_called_once()
        self.assertEqual(self.emit.call_args.kwargs['translation']['zh'], '样例')
        saved = json.loads((self.root / 'subtitle-progress.json').read_text(encoding='utf8'))
        self.assertEqual(saved['segments'][0]['zh'], '样例')

    def test_no_translation_for_chinese(self):
        rows = pipeline.translate_rows([dict(self.row, language='yue')], 'mixed', self.args, self.root)
        self.assertEqual(rows[0]['zh'], self.row['text'])
        self.chat.assert_not_called()

    def test_serial_video_counts_skips_separately_and_reuses_cached_dialogue(self):
        rows = [dict(self.row, id=i, start=i, end=i+1, text=text)
                for i, text in enumerate(['Ahh!', '[sighs] Wait!', '(laughter)', 'Go!'])]
        saved = pipeline.translate_rows(rows, 'en', self.args, self.root)
        self.assertEqual([call.args[0][0]['text'] for call in self.batch.call_args_list], ['Wait!', 'Go!'])
        self.assertEqual([r['text'] for r in saved], [r['text'] for r in rows])
        self.assertEqual(self.emit.call_args.kwargs['counts'], {'total': 4, 'translated': 2, 'skipped': 2, 'failed': 0})
        self.assertIn('跳过 2 条非对白', self.emit.call_args.args[2])
        self.assertEqual(saved, pipeline.translate_rows(rows, 'en', self.args, self.root))
        self.chat.assert_called_once()

    def test_embedded_sounds_can_be_overridden_individually_and_keep_existing_translations(self):
        rows = [dict(self.row, id=i, start=i, end=i+1, text=text, zh=zh)
                for i, (text, zh) in enumerate([('[sighs]', '叹息'), ('Oh!', ''), ('[gasps]', '')])]
        checkpoint = self.root / 'subtitle-progress.json'
        pipeline.write_json(checkpoint, {'language': 'en', 'origin': 'embedded', 'segments': rows})
        pipeline.translate_captions(self.args)
        self.chat.assert_not_called()
        initial = pipeline.read_checkpoint(self.root / 'transcript.json')
        self.assertFalse(initial['partial'])
        self.assertEqual(initial['segments'][0]['zh'], '叹息')
        self.assertNotIn('nonSpeech', initial['segments'][0])
        pipeline.write_json(checkpoint, initial)
        self.args.segment_id = 1
        pipeline.translate_captions(self.args)
        final = pipeline.read_checkpoint(self.root / 'transcript.json')
        self.assertEqual([row['zh'] for row in final['segments']], ['叹息', '样例', ''])
        self.assertNotIn('nonSpeech', final['segments'][1])
        self.assertTrue(final['segments'][2]['nonSpeech'])
        self.batch.assert_called_once()
        self.assertEqual(self.batch.call_args.args[0][0]['text'], 'Oh!')

    def test_lyrics_checkpoint_is_exempt_from_video_filter_on_retry(self):
        pipeline.write_json(self.root / 'subtitle-progress.json',
                            {'language': 'en', 'lyrics': {'separated': False},
                             'segments': [dict(self.row, text='Oh!')]})
        pipeline.translate_captions(self.args)
        self.batch.assert_called_once()

    def test_preview_still_records_timing_and_yields_during_playback(self):
        self.args.started = pipeline.time.monotonic()
        (self.root / '.playing').write_bytes(b'busy')
        sentence = SimpleNamespace(start=0, end=1, text='Example', words=[])
        with patch.object(pipeline.time, 'sleep') as sleep:
            pipeline.recognition_rows([sentence], 1, 'en', 10, True, job=self.args)
        sleep.assert_called_once_with(.32)
        self.assertGreaterEqual(self.args.plan['firstSentenceMs'], 0)
        self.chat.assert_not_called()

    def test_separated_song_reuses_whisper_and_releases_it_before_translation(self):
        refs = []

        class Recognizer:
            def __init__(self, *args, **kwargs):
                refs.append(weakref.ref(self))

            def transcribe(self, samples, **kwargs):
                sentence = SimpleNamespace(start=0, end=1, text='Sample', words=[])
                return [sentence], SimpleNamespace(language='en')

        def review(rows, candidates, language, recognizer, *args):
            self.assertIs(recognizer, refs[0]())
            return rows

        def load_chat(*args):
            self.assertEqual(len(refs), 1)
            self.assertIsNone(refs[0]())
            return self.chat.return_value

        self.chat.side_effect = load_chat
        (self.root / 'song.wav').write_bytes(b'original')
        (self.root / 'model.bin').write_bytes(b'fixture')
        info = {'streams': [{'codec_type': 'audio'}], 'format': {'duration': 2}}
        modules = {'vocals': SimpleNamespace(separate=lambda *a, **kw: b'voice'),
                   'faster_whisper': SimpleNamespace(WhisperModel=Recognizer)}
        vars(self.args).update(input='song.wav', ffmpeg='ffmpeg', audio_only=True, portable=True, prepare_only=False,
                               whisper_model=str(self.root), device='cpu', language='auto',
                               enhance=True, vocals_model=self.root / 'vocals.onnx')
        with patch.dict(sys.modules, modules), patch.object(embedded, 'probe', return_value=info), \
                patch('recognition.review_vocals', review):
            pipeline.process(self.args)
        self.chat.assert_called_once()

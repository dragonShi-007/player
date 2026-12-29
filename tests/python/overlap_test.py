import json
from pathlib import Path
import sys
import tempfile
from threading import Event
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import pipeline
import embedded


class OverlapTest(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        model = self.root / 'local.gguf'
        model.write_bytes(b'fixture')
        self.args = SimpleNamespace(directory=tmp.name, gguf=model, translation_model='local',
                                    transcript_only=True, plan=dict(overlap=True, availableGiB=24, threads=6))
        self.row = dict(id=0, start=0, end=1, text='Sample', language='en')
        self.chat = self.enterContext(patch.object(embedded, 'LocalChat'))
        self.batch = self.enterContext(patch.object(pipeline, 'translated_batch', return_value=[{'zh': '样例'}]))
        self.emit = self.enterContext(patch.object(pipeline, 'emit'))

    def create(self):
        schedule = self.args.overlap = pipeline.TranslationOverlap(self.args)
        self.addCleanup(schedule.close)
        return schedule

    def test_only_matching_speech_rows_reuse_their_translation(self):
        schedule = self.create()
        schedule.offer(self.row, 'mixed')
        schedule.collect()
        self.assertEqual(schedule.ready[schedule.key(self.row, 'en')], '样例')
        self.assertNotIn(schedule.key(dict(self.row, text='Other'), 'en'), schedule.ready)
        self.assertNotIn(schedule.key(self.row, 'ja'), schedule.ready)
        self.assertEqual(self.chat.call_args.args[1]['threads'], 3)
        chinese = dict(id=1, start=1, end=2, text='中文', language='zh')
        schedule.offer(chinese, 'mixed')
        rows = pipeline.translate_rows([self.row, chinese], 'mixed', self.args, self.root)
        self.assertEqual([r['zh'] for r in rows], ['样例', '中文'])
        self.batch.assert_called_once()
        schedule.close()
        self.chat.return_value.close.assert_called_once()

    def test_serial_under_memory_pressure_or_mlx_or_playback(self):
        for patch_plan in [dict(availableGiB=10), dict(mlxModel='model'), dict(overlap=False)]:
            with patch.dict(self.args.plan, patch_plan):
                self.create().offer(self.row, 'mixed')
        schedule = self.create()
        schedule.offer(dict(self.row, language='yue'), 'mixed')
        schedule.marker.touch()
        with patch.object(pipeline.time, 'sleep') as sleep:
            schedule.offer(self.row, 'mixed')
            sleep.assert_called_once()
        self.assertFalse(schedule.enabled)
        self.batch.assert_not_called()
        self.chat.assert_not_called()

    def test_failure_releases_translator_and_defers_retry(self):
        self.batch.side_effect = MemoryError('model')
        schedule = self.create()
        schedule.offer(self.row, 'mixed')
        schedule.collect()
        self.assertFalse(schedule.enabled)
        self.assertIsNone(schedule.pool)
        self.assertFalse(schedule.ready)
        self.chat.return_value.close.assert_called_once()

    def test_publish_original_before_waiting_for_translation(self):
        released = Event()
        def deferred(*args):
            if not released.wait(2):
                raise ValueError('blocked while waiting for extraction')
            return [{'zh': '样例'}]
        def emit(stage, *args, **kwargs):
            if stage == 'extracted':
                released.set()
        self.emit.side_effect = emit
        self.batch.side_effect = deferred
        schedule = self.create()
        schedule.offer(self.row, 'en')
        schedule.offer(dict(self.row, id=1), 'en')
        rows = pipeline.translate_rows([self.row], 'en', self.args, self.root)
        self.batch.assert_called_once()
        self.assertEqual(rows[0]['zh'], '样例')
        self.assertEqual(self.emit.call_args_list[0].args[0], 'extracted')
        self.assertEqual(self.emit.call_args.kwargs['translation']['zh'], '样例')
        saved = json.loads((self.root / 'subtitle-progress.json').read_text(encoding='utf8'))
        self.assertEqual(saved['segments'][0]['zh'], '样例')

"""No downloads. Exercise the real window, timestamp and retry paths."""
from importlib.util import find_spec
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import pipeline
import recognition
import sound_filter as sf


@unittest.skipUnless(find_spec('numpy'), '需要 numpy')
class AudioFilterTest(unittest.TestCase):
    def setUp(self):
        import numpy as np
        self.np = np
        self.part = np.full(3 * sf.RATE, .1, dtype='float32')
        self.plan = {'soundFilter': True}
        self.report = Mock()
        self.vad = Mock(side_effect=lambda x: np.zeros(len(x) // 512))
        self.net = Mock()
        self.load = self.enterContext(patch.object(sf, 'load', return_value=(self.vad, self.net)))
        self.gate = sf.SoundFilter(self.plan, self.report)
        self.emit = self.enterContext(patch.object(pipeline, 'emit'))

    def scores(self, part, label=23):
        count = 1 + (len(part) - sf.PATCH + sf.HOP - 1) // sf.HOP
        scores = self.np.zeros((count, 521), 'float32')
        scores[:, label] = .94
        self.net.run.return_value = [scores]
        return scores

    def test_only_known_non_dialogue_is_skipped(self):
        for label in (11, 13, 22, 23, 33, 36, 42, 62, 132, 283):
            with self.subTest(label=label):
                self.scores(self.part, label)
                self.assertTrue(self.gate.skip(0, self.part))
        self.assertEqual(self.plan['skippedSeconds'], 30)
        self.assertTrue(self.gate.all_skipped)
        self.assertEqual(self.load.call_count, 1)
        self.scores(self.part, 494)
        self.assertFalse(self.gate.skip(0, self.part))
        self.assertFalse(self.gate.all_skipped)

    def test_skip_vocal_events_despite_a_brief_vad_spike_and_weak_edges(self):
        blocks = (len(self.part) + 511) // 512
        raw, clean = self.np.zeros((2, blocks))
        raw[10], clean[10] = .55, .38
        for label in (13, 23, 33, 36, 42):
            with self.subTest(label=label):
                self.vad.side_effect = [raw, clean]
                scores = self.scores(self.part, label)
                scores[:, label] = .12
                scores[1, label], scores[1, 0] = .55, .16
                self.assertTrue(self.gate.skip(0, self.part))
        self.assertEqual(self.plan['skippedSeconds'], 15)

    def test_preserve_weak_words_confirmed_after_denoising(self):
        self.scores(self.part, 36)
        blocks = (len(self.part) + 511) // 512
        raw, clean = self.np.zeros((2, blocks))
        raw[8:10], clean[8:10] = .21, .24
        self.vad.side_effect = [raw, clean]
        self.assertFalse(self.gate.skip(0, self.part))
        self.assertEqual(self.vad.call_count, 2)
        self.assertEqual(self.plan['soundFilterStatus'], 'active')

    def test_continuous_background_keeps_stricter_speech_checks_even_with_a_sigh(self):
        scores = self.scores(self.part, 132)
        scores[0, 23] = .85
        scores[-1, 0] = .15
        self.assertFalse(self.gate.skip(0, self.part))
        scores[-1, 0] = 0
        blocks = (len(self.part) + 511) // 512
        raw, clean = self.np.zeros((2, blocks))
        raw[-3:] = .26
        clean[-1] = .18
        self.vad.side_effect = [raw, self.np.zeros(blocks), clean]
        self.assertFalse(self.gate.skip(0, self.part))
        self.assertFalse(self.gate.skip(0, self.part))
        self.assertEqual(self.plan['soundFilterStatus'], 'active')
        self.assertEqual(self.plan['skippedSeconds'], 0)

    def test_preserve_short_low_confidence_mixed_and_uncovered_tails(self):
        self.assertFalse(self.gate.skip(0, self.part[:sf.RATE]))
        self.net.run.assert_not_called()
        for label in (0, 1, 2, 3, 6, 9, 12, 31, 63):
            scores = self.scores(self.part)
            scores[-1, label] = .35
            self.assertFalse(self.gate.skip(0, self.part))
        self.scores(self.part)[:, 23] = .45
        self.assertFalse(self.gate.skip(0, self.part))
        self.scores(self.part)[-1, 23] = 0
        self.assertFalse(self.gate.skip(0, self.part))
        self.assertEqual(self.plan['skippedSeconds'], 0)
        self.part[-sf.HOP:] = .0008
        self.assertTrue(self.gate.skip(0, self.part))

    def test_speech_veto_and_second_opinion_do_not_change_pcm(self):
        # Aligned input: even zero padding must break the alias with the source.
        audio = self.part[:512 * 80]
        before = audio.copy()
        scores = self.np.zeros(80)

        def vad(x):
            x[-64:] = 0
            return scores

        self.vad.side_effect = vad
        scores[-1] = .8
        self.assertFalse(self.gate.skip(0, audio))
        scores[-6:] = .26
        self.assertFalse(self.gate.skip(0, audio))
        self.net.run.assert_not_called()
        self.vad.side_effect = [self.np.zeros(80), scores]
        self.scores(audio)
        self.assertFalse(self.gate.skip(0, audio))
        self.np.testing.assert_array_equal(audio, before)
        self.assertEqual(self.plan['skippedSeconds'], 0)

    def test_model_failure_keeps_current_and_following_windows(self):
        self.scores(self.part)[0, 0] = self.np.nan
        self.assertFalse(self.gate.skip(1, self.part))
        self.assertFalse(self.gate.skip(4, self.part))
        self.net.run.assert_called_once()
        self.assertEqual(self.plan['soundFilterStatus'], 'fallback')
        self.load.side_effect = OSError('missing model')
        self.assertFalse(sf.SoundFilter(self.plan, self.report).skip(0, self.part))

    def test_cpu_skips_before_whisper_keeps_words_and_original_clock(self):
        gap = self.np.zeros(sf.RATE, dtype='float32')
        audio = self.np.concatenate((self.part, gap, self.part))
        self.scores(audio[:int(3.5 * sf.RATE)])
        self.vad.side_effect = [self.np.zeros(110), self.np.zeros(110), self.np.ones(110)]
        word = SimpleNamespace(start=.6, end=1., word='Go!')
        segment = SimpleNamespace(start=.5, end=1., words=[word], text='Go!')
        recognizer = Mock(supported_languages=['en', 'zh'])
        recognizer.transcribe.return_value = ([segment], SimpleNamespace(language='en'))
        module = SimpleNamespace(WhisperModel=Mock(return_value=recognizer))
        args = SimpleNamespace(language='mixed', plan=self.plan, device='cpu')
        with patch.dict(sys.modules, {'faster_whisper': module}):
            rows, lang, _ = pipeline.recognize(lambda: iter([audio]), args, 'model', False, 10, 7, False)
        self.assertEqual(lang, 'mixed')
        recognizer.transcribe.assert_called_once()
        self.np.testing.assert_array_equal(recognizer.transcribe.call_args.args[0], audio[56000:])
        self.assertEqual(rows[0]['start'], 4)
        self.assertAlmostEqual(rows[0]['words'][0]['start'], 4.1)
        self.assertEqual(self.plan['skippedSeconds'], 3.5)

    def test_fixed_and_auto_detect_on_the_first_retained_window(self):
        for requested in ('auto', 'ja'):
            with self.subTest(requested=requested):
                gate = Mock()
                gate.skip.side_effect = [True, False, False]
                model = Mock()
                seg = SimpleNamespace(start=.1, end=.5, words=[], text='はい')
                model.transcribe.return_value = ([seg], SimpleNamespace(language='ja'))
                audio = self.np.tile(self.part, 21)
                rows, info = recognition.windowed_transcribe(audio, model, {}, requested, gate)
                self.assertEqual(info.language, 'ja')
                self.assertEqual(len(list(rows)), 2)
                self.assertEqual([c.kwargs['language'] for c in model.transcribe.call_args_list],
                                 [None if requested == 'auto' else 'ja', 'ja'])

    def test_mlx_uses_the_same_gate_and_does_not_retry_all_noise_on_cpu(self):
        with tempfile.TemporaryDirectory() as tmp:
            Path(tmp, 'config.json').write_text('{"n_vocab":51866}')
            Path(tmp, 'weights.npz').write_bytes(b'fixture')
            mlx = Mock()
            self.scores(self.part, 36)
            self.plan['mlxModel'] = tmp
            args = SimpleNamespace(language='mixed', plan=self.plan, device='cpu')
            with patch.dict(sys.modules, {'mlx_whisper': mlx}), \
                    patch.object(recognition, 'accelerator', return_value='MLX'), \
                    patch.object(pipeline, 'transcribe') as cpu:
                rows, _, _ = pipeline.recognize(self.part, args, 'model', False, 10, 3, False)
            self.assertEqual(rows, [])
            self.assertEqual(self.plan['skippedSeconds'], 3.)
            mlx.transcribe.assert_not_called()
            cpu.assert_not_called()

    def test_lyrics_and_disabled_video_do_not_load_classifier(self):
        self.load.reset_mock()
        for song, enabled in ((True, True), (False, False)):
            args = SimpleNamespace(language='en', device='cpu', plan={'soundFilter': enabled})
            with patch.object(pipeline, 'transcribe', return_value=([], args, None)) as cpu:
                pipeline.recognize(self.part, args, 'model', song, 10, 3, False)
                self.assertIsNone(cpu.call_args.args[1].sound_filter)
        self.load.assert_not_called()

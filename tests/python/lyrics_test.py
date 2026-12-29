"""Offline tests. The DSP tests use an identity model, never download weights."""
from importlib.util import find_spec
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import Mock, patch
import wave
import weakref

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import model_setup
import pipeline


class LyricsTests(unittest.TestCase):
    def route(self, requested, detected='ja', probability=0.95, supported=('ja', 'en')):
        events = []
        previous = []

        class Recognizer:
            def __init__(self, directory, **kwargs):
                if previous and previous[-1]() is not None:
                    raise AssertionError('识别模型不应同时驻留')
                previous.append(weakref.ref(self))
                self.directory = directory
                self.supported_languages = supported
                events.append(('load', directory, kwargs['local_files_only']))

            def transcribe(self, samples, **kwargs):
                events.append(('detect', self.directory, kwargs['language']))

                def decode():
                    events.append(('decode', self.directory))
                    yield samples
                return decode(), SimpleNamespace(language=detected, language_probability=probability)

        args = SimpleNamespace(language=requested, device='cpu', lyrics_language='ja')
        with patch.dict(sys.modules, {'faster_whisper': SimpleNamespace(WhisperModel=Recognizer)}), patch.object(pipeline, 'emit'):
            segments, _, used_specialist = pipeline.transcribe('audio', args, 'default', 'specialist', True, 10)
            self.assertEqual(list(segments), ['audio'])
            self.assertEqual(used_specialist, events[-1][1] == 'specialist')
        return events

    def test_auto_detects_then_releases_default_and_only_decodes_once(self):
        self.assertEqual(self.route('auto'), [
            ('load', 'default', True), ('detect', 'default', None),
            ('load', 'specialist', True), ('detect', 'specialist', 'ja'), ('decode', 'specialist')])

    def test_manual_match_skips_default(self):
        self.assertEqual(self.route('ja'), [
            ('load', 'specialist', True), ('detect', 'specialist', 'ja'), ('decode', 'specialist')])

    def test_other_languages_or_uncertain_detection_keep_default(self):
        for events in (self.route('auto', 'en'), self.route('auto', probability=0.3), self.route('en')):
            self.assertEqual(events[-1], ('decode', 'default'))
            self.assertEqual(len(events), 3)

    def test_english_only_model_cannot_silently_override_japanese(self):
        with self.assertRaisesRegex(ValueError, '不支持'):
            self.route('ja', supported=['en'])

    def test_vocals_recompute_recognition_and_leave_source_unchanged(self):
        with tempfile.TemporaryDirectory() as temporary:
            # Match process() even when Windows TEMP uses an 8.3 alias.
            folder = Path(temporary).resolve()
            (folder / 'model.bin').write_bytes(b'fixture')
            source = folder / 'source.wav'
            source.write_bytes(b'unchanged')
            args = SimpleNamespace(directory=temporary, input=source.name, audio_only=True, portable=True,
                                   prepare_only=False, transcript_only=True, whisper_model=temporary,
                                   device='cpu', language='auto')
            info = {'streams': [{'codec_type': 'audio'}], 'format': {'duration': 8}}
            sentence = SimpleNamespace(start=1.0, end=3.0, text='测试', words=[])
            separate = Mock(return_value=b'isolated')
            modules = {'embedded': SimpleNamespace(probe=lambda _: info), 'vocals': SimpleNamespace(separate=separate),
                       'faster_whisper.audio': SimpleNamespace(decode_audio=lambda media: media.read())}
            with patch.dict(sys.modules, modules), patch.object(pipeline, 'emit'), patch.object(
                    pipeline, 'transcribe', return_value=([sentence], SimpleNamespace(language='zh'), False)) as recognize:
                pipeline.process(args)
                args.vocals_model = folder / model_setup.VOCALS['name']
                pipeline.process(args)
                pipeline.process(args)
            self.assertEqual([call.args[0] for call in recognize.call_args_list], [b'unchanged', b'isolated'])
            self.assertEqual(separate.call_count, 1)
            self.assertEqual(separate.call_args.args[:3], (source, 0, args.vocals_model))
            self.assertEqual(source.read_bytes(), b'unchanged')
            result = json.loads((folder / 'transcript.json').read_text(encoding='utf8'))
            self.assertEqual(result['lyrics'], {'separated': True, 'usedSpecialist': False})
            self.assertEqual(list(folder.glob('*.wav')), [source])

    def test_vocals_are_never_applied_to_video(self):
        args = SimpleNamespace(directory='.', input='unused', audio_only=False, vocals_model=Path('model.onnx'))
        with self.assertRaisesRegex(ValueError, '仅用于音乐'):
            pipeline.process(args)

    def test_optional_install_is_independent_of_base_pack(self):
        with patch.object(model_setup, 'install_weights') as install:
            root, offline = Path('base'), Path('external')
            model_setup.install(root, 'vocals-offline', offline, print)
            install.assert_called_once_with(root, 'offline', offline, print, [model_setup.VOCALS])
            self.assertEqual(len(model_setup.PACK), 2)
            self.assertEqual(list(model_setup.sources(model_setup.VOCALS, 'official')),
                             [('GitHub · UVR', model_setup.VOCALS['url'])])


@unittest.skipUnless(all(find_spec(name) for name in ('av', 'numpy', 'onnxruntime')), '需要桌面推理环境')
class VocalAudioTests(unittest.TestCase):
    def test_padded_blocks_preserve_tail_and_do_not_shift_time(self):
        import numpy as np
        import vocals

        class Identity:
            @staticmethod
            def run(outputs, data):
                return [data['input']]

        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / '短音频 #%.wav'
            length = vocals.STEP * 2 + 137
            data = np.zeros((length, 2), dtype='<i2')
            for index in (22, vocals.STEP - 1, vocals.STEP + 1, length - 22):
                data[index, :] = 30000
            with wave.open(str(source), 'wb') as output:
                output.setparams((2, 2, vocals.RATE, 0, 'NONE', 'not compressed'))
                output.writeframes(data.tobytes())
            with patch.object(vocals, 'verified', return_value=True), patch.object(
                    vocals.ort, 'InferenceSession', return_value=Identity()):
                result = vocals.separate(source, 0, Path('unused'), Mock())
            self.assertLessEqual(abs(len(result) - round(length * 16000 / vocals.RATE)), 1)
            self.assertTrue(np.isfinite(result).all())
            for index in (22, vocals.STEP, length - 22):
                center = round(index * 16000 / vocals.RATE)
                self.assertGreater(np.max(np.abs(result[center - 2:center + 3])), 0.1)

    def test_unverified_model_is_not_loaded(self):
        import vocals
        with tempfile.TemporaryDirectory() as temporary, patch.object(vocals.ort, 'InferenceSession') as load:
            with self.assertRaisesRegex(ValueError, '校验失败'):
                vocals.separate(Path('unused'), 0, Path(temporary) / 'invalid.onnx', Mock())
            load.assert_not_called()

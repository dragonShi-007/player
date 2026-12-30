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

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import model_setup
import pipeline


class LyricsTests(unittest.TestCase):
    def test_auto_and_manual_use_one_local_recognizer(self):
        for requested in ('auto', 'ja', 'en'):
            with self.subTest(requested=requested):
                load = Mock()
                load.return_value.supported_languages = ['ja', 'en']
                load.return_value.transcribe.return_value = (['audio'], SimpleNamespace(language='ja'))
                args = SimpleNamespace(language=requested, device='cpu')
                with patch.dict(sys.modules, {'faster_whisper': SimpleNamespace(WhisperModel=load)}):
                    segments, info, recognizer = pipeline.transcribe('audio', args, 'default', True, 10)
                self.assertIs(recognizer, load.return_value)
                self.assertEqual(segments, ['audio'])
                load.assert_called_once_with('default', device='cpu', compute_type='int8', local_files_only=True)
                recognizer.transcribe.assert_called_once()
                self.assertEqual(recognizer.transcribe.call_args.kwargs['language'],
                                 None if requested == 'auto' else requested)

    def test_english_only_model_cannot_silently_override_japanese(self):
        load = Mock()
        load.return_value.supported_languages = ['en']
        args = SimpleNamespace(language='ja', device='cpu')
        with patch.dict(sys.modules, {'faster_whisper': SimpleNamespace(WhisperModel=load)}):
            with self.assertRaisesRegex(ValueError, '不支持'):
                pipeline.transcribe('audio', args, 'default', True, 10)
        load.return_value.transcribe.assert_not_called()

    def test_old_lyrics_can_resume_translation_without_the_model_binding(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'subtitle-progress.json'
            path.write_text(json.dumps({'sourceKey': {'track': 0, 'lyricsModel': ['ja', 'old']},
                                        'lyrics': {'separated': True, 'usedSpecialist': True}}))
            self.assertEqual(pipeline.read_checkpoint(path), {
                'sourceKey': {'track': 0}, 'lyrics': {'separated': True}})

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
                    pipeline, 'transcribe', return_value=([sentence], SimpleNamespace(language='zh'), None)) as recognize:
                pipeline.process(args)
                args.vocals_model = folder / model_setup.VOCALS['name']
                pipeline.process(args)
                pipeline.process(args)
            self.assertEqual([call.args[0] for call in recognize.call_args_list], [b'unchanged', b'isolated'])
            self.assertEqual(separate.call_count, 1)
            self.assertEqual(separate.call_args.args[:3], (source, 0, args.vocals_model))
            self.assertEqual(source.read_bytes(), b'unchanged')
            result = json.loads((folder / 'transcript.json').read_text(encoding='utf8'))
            self.assertEqual(result['lyrics'], {'separated': True})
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

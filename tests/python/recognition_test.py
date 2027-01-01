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
    def test_resume_keeps_completed_words_and_offsets_only_remaining_audio(self):
        import numpy as np
        samples = np.ones(5 * 16000, dtype=np.float32)
        with tempfile.TemporaryDirectory() as folder:
            journal = Path(folder) / "task.jsonl"
            args = SimpleNamespace(device='cpu', language='auto', speech_key={'track': 2}, speech_journal=journal)
            first = SimpleNamespace(start=.25, end=2, text='first', words=[SimpleNamespace(start=.5, end=2, word='first')])
            second = SimpleNamespace(start=.5, end=1.5, text='next', words=[SimpleNamespace(start=.75, end=1, word='next')])
            with patch.object(pipeline, 'emit'), patch.object(pipeline, 'transcribe', return_value=(
                    [first], SimpleNamespace(language='en'), None)):
                pipeline.recognize(samples, args, 'model', False, 10, 5, True)
            with journal.open('ab') as file:
                file.write(b'{"id":')
            with patch.object(pipeline, 'emit'), patch.object(pipeline, 'transcribe', return_value=(
                    [second], SimpleNamespace(language='en'), None)) as decode:
                rows, language, _ = pipeline.recognize(samples, args, 'model', False, 10, 5, True)
            self.assertEqual(len(decode.call_args.args[0]), 3 * 16000)
            self.assertEqual(language, 'en')
            self.assertEqual([(row['id'], row['text'], row['start']) for row in rows],
                             [(0, 'first', .25), (1, 'next', 2.5)])
            self.assertEqual([row['words'][0]['start'] for row in rows], [.5, 2.75])
            self.assertEqual(pipeline.saved_speech(journal, {'track': 3}, 5)[1], [])
            self.assertEqual(len(pipeline.saved_speech(journal, args.speech_key, 5)[1]), 2)
            blocks = lambda: iter([samples[:4000], samples[4000:]])
            self.assertEqual(sum(len(x) for x in pipeline.remaining_audio(blocks, 2)()), 3 * 16000)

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
            segments, info = recognition.windowed_transcribe(samples, model, {'word_timestamps': True}, 'mixed', None)
            self.assertEqual(info.language, 'mixed')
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

    def test_streamed_frames_preserve_all_boundaries_and_read_a_window_at_a_time(self):
        import numpy as np
        samples = np.ones(122 * recognition.RATE, dtype=np.float32)
        samples[6 * recognition.RATE:7 * recognition.RATE] = 0
        samples[29 * recognition.RATE:51 * recognition.RATE] = 0
        read = 0

        def frames():
            nonlocal read
            for start in range(0, len(samples), 8191):
                block = samples[start:start + 8191]
                read += len(block)
                yield block

        streamed = recognition.audio_windows(frames)
        first = next(streamed)
        self.assertLess(read, 19 * recognition.RATE)
        expected = list(recognition.audio_windows(samples))
        actual = [first, *streamed]
        self.assertEqual(read, len(samples))
        self.assertEqual([start for start, _ in actual], [start for start, _ in expected])
        for (_, left), (_, right) in zip(actual, expected):
            np.testing.assert_array_equal(left, right)


class AccelerationTests(unittest.TestCase):
    def test_windows_runtime_uses_absolute_library_paths(self):
        import ctypes
        with tempfile.TemporaryDirectory() as folder, patch('os.get_exec_path', return_value=['.', folder]), \
                patch.object(ctypes, 'WinDLL', create=True) as load:
            self.assertEqual(recognition.windows_cuda_memory(), 0)
            load.assert_not_called()
            for name in ['cublas64_12.dll', 'cudnn64_9.dll', 'cudnn_ops64_9.dll']:
                (Path(folder) / name).touch()
            self.assertIsNone(recognition.windows_cuda_memory())
            self.assertEqual(load.call_count, 3)
            self.assertTrue(all(Path(call.args[0]).parent == Path(folder) for call in load.call_args_list))

    def test_cuda_checks_vram_and_supported_types(self):
        driver = Mock()
        driver.get_cuda_device_count.return_value = 1
        driver.get_supported_compute_types.return_value = {'float16', 'int8_float16'}
        with patch.dict(sys.modules, {'ctranslate2': driver}), patch.object(sys, 'platform', 'win32'), \
                patch.object(recognition, 'windows_cuda_memory') as memory:
            self.assertEqual(recognition.accelerator({'windows': True}, 'cpu'), 'CUDA')
            self.assertIsNone(recognition.accelerator({'cpuOnly': True, 'windows': True}, 'cuda'))
            memory.return_value = 1024**3
            self.assertIsNone(recognition.cuda_compute_type({}))
            memory.return_value = 3 * 1024**3
            self.assertEqual(recognition.cuda_compute_type({}), 'int8_float16')
            memory.return_value = 8 * 1024**3
            self.assertEqual(recognition.cuda_compute_type({}), 'float16')
            self.assertEqual(recognition.cuda_compute_type({'tier': 'compact'}), 'int8_float16')
            driver.get_supported_compute_types.return_value = {'float32'}
            self.assertIsNone(recognition.cuda_compute_type({}))

    def test_mid_decode_error_restarts_preview_once_and_keeps_thread_limits(self):
        def sentence(text):
            return SimpleNamespace(start=0, end=2, text=text, words=[])

        def broken():
            yield sentence('partial GPU output')
            raise RuntimeError('CUDA out of memory')

        model = Mock()
        info = SimpleNamespace(language='en')
        model.return_value.transcribe.side_effect = [(broken(), info), ([sentence('CPU result')], info)]
        args = SimpleNamespace(language='auto', device='cpu', plan={'windows': True, 'threads': 4})
        with patch.dict(sys.modules, {'faster_whisper': SimpleNamespace(WhisperModel=model)}), \
                patch.object(sys, 'platform', 'win32'), patch.object(pipeline, 'emit') as emit, \
                patch.object(recognition, 'cuda_compute_type', return_value='float16'):
            rows, language, recognizer = pipeline.recognize('audio', args, 'model', False, 10, 20, True)
        self.assertEqual(language, 'en')
        self.assertIsNone(recognizer)
        self.assertEqual([(r['id'], r['text']) for r in rows], [(0, 'CPU result')])
        self.assertEqual([(c.kwargs['device'], c.kwargs['compute_type'], c.kwargs['cpu_threads'])
                          for c in model.call_args_list], [('cuda', 'float16', 4), ('cpu', 'int8', 4)])
        self.assertEqual([c.args[0] for c in emit.call_args_list],
                         ['transcribing', 'transcribing', 'recognition-reset', 'transcribing'])

    def test_mlx_mixed_local_windows_and_release(self):
        import numpy as np
        unit = np.ones(recognition.RATE * 3, dtype=np.float32)
        samples = np.concatenate([unit, np.zeros(recognition.RATE, dtype=np.float32), unit])
        mlx = Mock()
        mlx.transcribe.side_effect = [
            {'language': lang, 'segments': [{'text': text, 'start': 0.4, 'end': 1.9,
                                             'words': [{'word': text, 'start': 0.5, 'end': 1.8}]}]}
            for lang, text in [('zh', '测试'), ('ja', 'こんにちは')]]
        holder = SimpleNamespace(model='loaded', model_path='path')
        modules = {'mlx_whisper': mlx, 'mlx_whisper.transcribe': SimpleNamespace(ModelHolder=holder),
                   'mlx.core': Mock()}
        with tempfile.TemporaryDirectory() as folder, patch.dict(sys.modules, modules), \
                patch.object(sys, 'platform', 'darwin'), patch.object(recognition.platform, 'machine', return_value='arm64'), \
                patch.object(pipeline, 'emit'), patch.object(pipeline, 'transcribe') as cpu:
            args = SimpleNamespace(device='cpu', plan={'mlxModel': folder}, language='mixed')
            self.assertEqual(recognition.accelerator(args.plan, 'cpu'), 'MLX')
            with self.assertRaises(ValueError):
                recognition.mlx_transcribe(samples, 'nonlocal/model-name', 'auto')
            mlx.transcribe.assert_not_called()
            (Path(folder) / 'config.json').write_text('{"n_vocab":51866}')
            (Path(folder) / 'weights.safetensors').write_bytes(b'fixture')
            rows, lang, recognizer = pipeline.recognize(samples, args, 'model', True, 10, 7, True)
            cpu.assert_not_called()
        self.assertEqual((lang, recognizer), ('mixed', None))
        self.assertEqual([r['language'] for r in rows], ['zh', 'ja'])
        self.assertEqual(rows[1]['words'][0]['start'], 4.0)
        self.assertEqual(mlx.transcribe.call_count, 2)
        for call in mlx.transcribe.call_args_list:
            self.assertEqual(call.kwargs['path_or_hf_repo'], folder)
            self.assertIsNone(call.kwargs['language'])
        self.assertIsNone(holder.model)
        modules['mlx.core'].clear_cache.assert_called_once()

    def test_translation_releases_gguf_and_reuses_budget(self):
        engine = Mock()
        engine.return_value.create_chat_completion.return_value = {
            'choices': [{'message': {'content': '{"zh":"你好"}'}, 'finish_reason': 'stop'}]}
        with tempfile.TemporaryDirectory() as folder, patch.dict(sys.modules, {'llama_cpp': Mock(Llama=engine)}), \
                patch.object(pipeline, 'emit'):
            weights = Path(folder) / 'local.gguf'
            weights.write_bytes(b'fixture')
            args = SimpleNamespace(translation_model='local:test', gguf=weights, plan={'threads': 4, 'batch': 128})
            rows = [{'id': i, 'text': 'Hello', 'start': i, 'end': i + 1} for i in range(2)]
            result = pipeline.translate_rows(rows, 'en', args, folder)
        self.assertTrue(all(r['zh'] == '你好' for r in result))
        engine.assert_called_once()
        self.assertEqual(engine.call_args.kwargs['n_threads'], 4)
        self.assertEqual(engine.call_args.kwargs['n_batch'], 128)
        engine.return_value.close.assert_called_once()

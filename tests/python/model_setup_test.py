import hashlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import embedded
import model_setup as setup


class Response(io.BytesIO):
    def __init__(self, data, status=200, content_range=None):
        super().__init__(data)
        self.status = status
        self.headers = {'Content-Length': str(len(data)), 'Content-Range': content_range}


class ModelSetupTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.directory = Path(temporary.name) / '用户 目录'
        self.directory.mkdir()
        self.partial = self.directory / 'model.bin.part'
        self.target = self.directory / 'model.bin'
        self.data = b'local-model'
        self.item = {**setup.PACK[0], 'size': len(self.data), 'sha256': hashlib.sha256(self.data).hexdigest()}
        self.events = Mock()

    def install(self, source='auto', offline=None):
        setup.install_weights(self.directory, source, offline, self.events, [self.item])

    def test_resume_checks_range_and_only_appends_missing_bytes(self):
        self.partial.write_bytes(b'local')
        with patch.object(setup, 'open_https', return_value=Response(b'-model', 206, 'bytes 5-10/11')) as get:
            self.install()
            self.assertEqual(get.call_args.args[1], 5)
        self.assertEqual(self.target.read_bytes(), self.data)
        self.assertFalse(self.partial.exists())
        self.assertEqual(self.events.call_args.args[1], 95)

    def test_wrong_range_does_not_corrupt_prefix_and_200_restarts(self):
        self.partial.write_bytes(b'local')
        with patch.object(setup, 'open_https', return_value=Response(b'-model', 206, 'bytes 3-8/11')):
            with self.assertRaisesRegex(ValueError, '续传区间'):
                setup.download('https://test.invalid', self.partial, 11, self.events)
        self.assertEqual(self.partial.read_bytes(), b'local')
        with patch.object(setup, 'open_https', return_value=Response(self.data)):
            self.install()
        self.assertEqual(self.target.read_bytes(), self.data)

    def test_mirror_failure_switches_to_official_and_reuses_verified_file(self):
        with patch.object(setup, 'sources', return_value=[('镜像', 'https://first'), ('官方', 'https://second')]), \
                patch.object(setup, 'open_https', side_effect=[TimeoutError(), TimeoutError(), Response(self.data)]) as get:
            self.install()
            self.assertEqual(get.call_args.args[0], 'https://second')
            self.install()
            self.assertEqual(get.call_count, 3)

    def test_damaged_download_does_not_replace_existing_file(self):
        self.target.write_bytes(b'old')
        with patch.object(setup, 'open_https', side_effect=lambda *_: Response(b'x' * len(self.data))):
            with self.assertRaisesRegex(ValueError, '校验失败'):
                self.install()
        self.assertEqual(self.target.read_bytes(), b'old')
        self.assertFalse(self.partial.exists())

    def test_offline_install_never_requests_network_and_checks_hash(self):
        folder = self.directory / '离线模型'
        folder.mkdir()
        source = folder / self.target.name
        with patch.object(setup, 'open_https') as get:
            source.write_bytes(b'x' * len(self.data))
            with self.assertRaisesRegex(ValueError, '校验失败'):
                self.install('offline', folder)
            self.assertFalse(self.target.exists())
            source.write_bytes(self.data)
            self.install('offline', folder)
            self.assertEqual(self.target.read_bytes(), self.data)
            get.assert_not_called()

    def test_source_selection_and_low_space(self):
        for item in setup.PACK:
            domestic = list(setup.sources(item, 'china'))
            self.assertTrue(domestic)
            self.assertFalse(any('huggingface.co/' in url for _, url in domestic))
            self.assertTrue(all(url.startswith('https://') for _, url in domestic))
            self.assertEqual(list(setup.sources(item, 'auto'))[-1], next(setup.sources(item, 'official')))
        with patch.object(setup.shutil, 'disk_usage', return_value=Mock(free=10)), patch.object(setup, 'open_https') as get:
            with self.assertRaisesRegex(ValueError, '磁盘空间'):
                self.install()
            get.assert_not_called()

    def test_encoder_check_uses_a_full_window_without_extra_padding(self):
        def extractor(samples, padding=160):
            return Mock(shape=(128, (samples + padding) // 160))
        numpy = Mock()
        numpy.zeros.side_effect = lambda length, dtype: length
        with patch.dict(sys.modules, {'numpy': numpy}):
            self.assertEqual(setup.whisper_test_features(extractor).shape, (128, 3000))
        numpy.zeros.assert_called_once_with(480000, dtype='float32')

    def test_setup_only_marks_ready_after_both_engines_load(self):
        support = self.directory / 'whisper'
        support.mkdir()
        for name in setup.SUPPORT:
            (support / name).write_bytes(b'support')
        config = Path(setup.__file__).with_name('preprocessor_config.json').read_bytes()
        (support / 'preprocessor_config.json').write_bytes(config)
        for item in setup.PACK:
            (self.directory / item['name']).write_bytes(b'fixture')
        whisper = MagicMock()
        features = whisper.return_value.feature_extractor.return_value
        features.shape = (80, 3000)
        llama = Mock(side_effect=ValueError('模型无法载入'))
        with patch.dict(sys.modules, {'numpy': Mock(), 'faster_whisper': Mock(WhisperModel=whisper),
                                      'llama_cpp': Mock(Llama=llama)}), \
                patch.object(setup, '__file__', str(self.directory / 'model_setup.py')), patch.object(setup, 'install_weights'):
            with self.assertRaisesRegex(ValueError, '128 维'):
                setup.install(self.directory, 'auto', None, self.events)
            self.assertFalse((self.directory / 'ready').exists())
            llama.assert_not_called()
            whisper.return_value.encode.assert_not_called()
            features.shape = (128, 3000)
            with self.assertRaisesRegex(ValueError, '无法载入'):
                setup.install(self.directory, 'auto', None, self.events)
            whisper.return_value.encode.assert_called_once_with(features)
            self.assertFalse((self.directory / 'ready').exists())
            llama.side_effect = None
            setup.install(self.directory, 'auto', None, self.events)
            llama.return_value.close.assert_called_once()
        sizes = json.loads((self.directory / 'ready').read_text(encoding='utf8'))
        self.assertEqual(sizes['model.bin'], len(b'fixture'))
        self.assertEqual(sizes['tokenizer.json'], len(b'support'))
        self.assertEqual(sizes['preprocessor_config.json'], len(config))
        self.assertEqual(json.loads((self.directory / 'preprocessor_config.json').read_bytes())['feature_size'], 128)
        self.assertEqual(self.events.call_args.args[1], 100)

    def test_individual_install_does_not_load_or_invalidate_the_other_model(self):
        support = self.directory / 'whisper'
        support.mkdir()
        for name in setup.SUPPORT:
            (support / name).write_bytes(b'support')
        for item in setup.PACK:
            (self.directory / item['name']).write_bytes(b'fixture')
        with patch.object(setup, '__file__', str(self.directory / 'model_setup.py')), \
                patch.object(setup, 'install_weights') as install, patch.object(setup, 'verify_whisper') as speech, \
                patch.object(embedded, 'load_translator') as translator:
            setup.install(self.directory, 'auto', None, self.events, 'gemma')
            speech.assert_not_called()
            self.assertEqual(install.call_args.args[-1], [setup.PACK[1]])
            setup.install(self.directory, 'auto', None, self.events, 'whisper')
            self.assertEqual(install.call_args.args[-1], [setup.PACK[0]])
            translator.assert_called_once()
            speech.assert_called_once()
        sizes = json.loads((self.directory / 'ready').read_text(encoding='utf8'))
        for item in setup.PACK:
            self.assertEqual(sizes[item['name']], 7)

    def test_metal_fallback_is_local_and_reuses_cpu_model(self):
        self.target.write_bytes(self.data)
        cpu = Mock()
        cpu.create_chat_completion.return_value = {
            'choices': [{'message': {'content': '{"zh":"你好"}'}, 'finish_reason': 'stop'}]}
        engine = Mock(side_effect=[RuntimeError('Metal allocation failed'), cpu])
        body = {'messages': [], 'format': {}, 'options': {'temperature': 0, 'num_predict': 50}}
        with patch.object(sys, 'platform', 'darwin'), patch.dict(sys.modules, {'llama_cpp': Mock(Llama=engine)}):
            chat = embedded.LocalChat(str(self.target))
            chat(body)
            chat(body)
        self.assertEqual([call.kwargs['n_gpu_layers'] for call in engine.call_args_list], [-1, 0])
        self.assertEqual(cpu.create_chat_completion.call_count, 2)

    def test_mac_cpu_only_setting_skips_metal(self):
        engine = Mock()
        plan = {'translationCpuOnly': True}
        with patch.object(sys, 'platform', 'darwin'), patch.dict(sys.modules, {'llama_cpp': Mock(Llama=engine)}):
            embedded.load_translator(self.target, 512, plan)
        engine.assert_called_once_with(model_path=str(self.target), n_ctx=512, n_gpu_layers=0, verbose=False)
        self.assertEqual(plan['translationDevice'], 'CPU')

    def test_windows_uses_cpu_without_trying_metal(self):
        engine = Mock()
        with patch.object(sys, 'platform', 'win32'), patch.dict(sys.modules, {'llama_cpp': Mock(Llama=engine)}):
            embedded.load_translator(self.target, 512)
        engine.assert_called_once_with(model_path=str(self.target), n_ctx=512, n_gpu_layers=0, verbose=False)

    def test_embedded_translation_reuses_loaded_engine_and_schema(self):
        self.target.write_bytes(self.data)
        engine = Mock()
        engine.return_value.create_chat_completion.return_value = {
            'choices': [{'message': {'content': '{"zh":"你好"}'}, 'finish_reason': 'stop'}]}
        body = {'messages': [], 'format': {'type': 'object'}, 'options': {'temperature': 0, 'num_predict': 100}}
        with patch.dict(sys.modules, {'llama_cpp': Mock(Llama=engine)}):
            chat = embedded.LocalChat(str(self.target))
            chat(body)
            result = chat(body)
        self.assertEqual(json.loads(result['message']['content'])['zh'], '你好')
        engine.assert_called_once()
        self.assertNotIn('chat_format', engine.call_args.kwargs)
        self.assertEqual(engine.return_value.create_chat_completion.call_args.kwargs['response_format']['schema'], body['format'])

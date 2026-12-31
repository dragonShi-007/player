"""Platform-independent tests for the Apple acceleration and retry boundaries."""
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


class AppleTests(unittest.TestCase):
    def test_dynamic_drop_protection_releases_without_restarting_model(self):
        with tempfile.TemporaryDirectory() as folder:
            marker = Path(folder) / '.playing'
            marker.write_text('busy')
            normal = pipeline.playback_delay(marker, .08)
            marker.write_text('protect')
            self.assertGreater(pipeline.playback_delay(marker, .08), normal)
            marker.unlink()
            self.assertEqual(pipeline.playback_delay(marker, .08), .08)


    def test_videotoolbox_retries_decode_then_encode_preserving_tracks(self):
        info = {'format': {'duration': 3}, 'streams': [{'codec_type': 'video', 'codec_name': 'hevc'},
                {'codec_type': 'audio', 'codec_name': 'aac'}, {'codec_type': 'audio', 'codec_name': 'ac3'}]}
        commands = []

        def render(command, report):
            commands.append(command)
            if len(commands) < 3:
                raise ValueError('unsupported')
            Path(command[-1]).write_bytes(b'final')

        with tempfile.TemporaryDirectory() as folder, patch.object(sys, 'platform', 'darwin'), \
                patch.object(pipeline.platform, 'machine', return_value='arm64'), \
                patch.object(pipeline, 'run_media', side_effect=render), patch.object(pipeline, 'emit'):
            pipeline.prepare_video(Path(folder) / 'test.mov', folder, 'ffmpeg', info=info, library=True)
        self.assertLess(commands[0].index('-hwaccel'), commands[0].index('-i'))
        self.assertIn('h264_videotoolbox', commands[0])
        self.assertNotIn('-hwaccel', commands[1])
        self.assertIn('h264_videotoolbox', commands[1])
        self.assertIn('libx264', commands[2])
        for command in commands:
            self.assertIn('0:a', command)

    @unittest.skipUnless(find_spec('numpy'), '需要 numpy')
    def test_stream_restart_on_mlx_failure(self):
        import numpy as np
        def stream():
            yield np.ones(8000, dtype=np.float32)
            yield np.zeros(8000, dtype=np.float32)

        def fail(samples, *args):
            next(samples())
            raise RuntimeError('no device')

        args = SimpleNamespace(language='en', plan={'mlxModel': 'local'}, device='cpu')
        row = SimpleNamespace(start=0, end=1, text='test', words=[])
        with patch.object(recognition, 'accelerator', return_value='MLX'), \
                patch.object(recognition, 'mlx_transcribe', side_effect=fail), patch.object(pipeline, 'emit'), \
                patch.object(pipeline, 'transcribe', return_value=([row], args, None)) as fallback:
            pipeline.recognize(stream, args, None, False, 0, 1, True)
        np.testing.assert_array_equal(fallback.call_args.args[0], np.concatenate(list(stream())))
        self.assertEqual(args.plan['speechDevice'], 'CPU')


@unittest.skipUnless(all(find_spec(name) for name in ('av', 'numpy', 'onnxruntime')), '需要桌面推理环境')
class CoreMLTests(unittest.TestCase):
    def test_coreml_retries_only_failed_block(self):
        import numpy as np
        import vocals
        accelerated = Mock()
        accelerated.get_providers.return_value = ['CoreMLExecutionProvider']
        plan = {'appleSilicon': True}
        with patch.object(vocals.ort, 'get_available_providers', return_value=['CoreMLExecutionProvider']), \
                patch.object(vocals, 'session_for', side_effect=[accelerated, Mock()]) as load, \
                patch.object(vocals, '_blocks', return_value=[(1, 1), (2, 1), (3, 1)]), \
                patch.object(vocals, '_infer', side_effect=[np.array([1]), np.array([np.nan]),
                                                          np.array([2]), np.array([3])]) as infer:
            output = list(vocals.vocal_blocks(None, 0, None, None, plan))
        self.assertEqual([call.args[1] for call in infer.call_args_list], [1, 2, 2, 3])
        self.assertEqual([call.args[2] for call in load.call_args_list], [True, False])
        self.assertEqual(np.concatenate(output).tolist(), [1, 2, 3])
        self.assertEqual(plan['vocalDevice'], 'CPU')

    def test_no_coreml_for_cpu_preference_or_other_platforms(self):
        import vocals
        with patch.object(vocals.ort, 'get_available_providers') as probe, \
                patch.object(vocals, '_blocks', return_value=[]), patch.object(vocals, 'session_for') as load:
            for plan in [{'windows': True}, {'appleSilicon': True, 'cpuOnly': True}]:
                list(vocals.vocal_blocks(None, 0, None, None, plan))
            probe.assert_not_called()
            self.assertEqual([c.args[2] for c in load.call_args_list], [False, False])

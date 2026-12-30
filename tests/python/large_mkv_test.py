from pathlib import Path
import json
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import pipeline


class LargeMovieTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.folder = Path(temp.name)
        self.source = self.folder / '电影.mkv'
        self.source.write_bytes(b'source')
        # Exercise the large-file branch without writing gigabytes in CI.
        for field, value in [('LARGE_VIDEO', 1), ('emit', lambda *args: None)]:
            substitute = patch.object(pipeline, field, value)
            substitute.start()
            self.addCleanup(substitute.stop)

    def prepare(self, codec):
        info = {'streams': [{'codec_type': 'video', 'codec_name': codec, 'pix_fmt': 'yuv420p'}],
                'format': {'duration': 200}}
        return pipeline.prepare_video(self.source, self.folder, 'ffmpeg', allow_direct=False, library=True, info=info)

    def test_large_file_never_falls_back_to_automatic_full_encoding(self):
        with patch.object(pipeline, 'run_media', side_effect=ValueError('failed')) as run, \
                patch.object(pipeline, 'opening_clip'):
            with self.assertRaises(pipeline.PlaybackChoiceRequired):
                self.prepare('mpeg4')
            run.assert_not_called()
            with self.assertRaises(pipeline.PlaybackChoiceRequired):
                self.prepare('h264')
            run.assert_called_once()
            self.assertNotIn('+faststart', run.call_args.args[0])
            self.assertEqual(self.source.read_bytes(), b'source')

    def test_no_space_stops_before_writing_output(self):
        with patch.object(shutil, 'disk_usage', return_value=SimpleNamespace(free=0)), \
                patch.object(pipeline, 'run_media') as run:
            with self.assertRaisesRegex(pipeline.PlaybackChoiceRequired, '空间'):
                self.prepare('h264')
            run.assert_not_called()

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'requires FFmpeg')
    def test_apple_silicon_remux_preserves_video_packets_and_all_audio_tracks(self):
        encoders = subprocess.check_output(['ffmpeg', '-hide_banner', '-encoders'])
        for encoder, pixel, tag in [('libx264', 'yuv420p', 'avc1'), ('libx265', 'yuv420p10le', 'hvc1')]:
            if encoder.encode() not in encoders:
                self.skipTest(f'{encoder} unavailable')
            with self.subTest(encoder=encoder):
                options = ['-x265-params', 'pools=none:frame-threads=1:log-level=error'] if encoder == 'libx265' else []
                subprocess.run(['ffmpeg', '-y', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i',
                                'testsrc2=s=160x90:r=12:d=2', '-f', 'lavfi', '-i', 'anullsrc=d=2',
                                '-map', '0:v', '-map', '1:a', '-map', '1:a', '-c:v', encoder, '-threads:v', '1',
                                *options, '-pix_fmt', pixel, '-c:a:0', 'aac', '-c:a:1', 'ac3', str(self.source)], check=True)
                args = SimpleNamespace(input=str(self.source), directory=str(self.folder), ffmpeg='ffmpeg',
                                       ffprobe='ffprobe', library_video=True, force_transcode=False)
                with patch.object(sys, 'platform', 'darwin'), patch.object(shutil, 'disk_usage', return_value=SimpleNamespace(free=2**32)):
                    pipeline.compatible_playback(args)
                def packets(path):
                    raw = subprocess.check_output(['ffprobe', '-v', 'error', '-select_streams', 'v:0',
                        '-show_packets', '-show_data_hash', 'sha256', '-show_entries', 'packet=data_hash',
                        '-of', 'json', str(path)])
                    return [p['data_hash'] for p in json.loads(raw)['packets']]
                source = packets(self.source)
                self.assertEqual(len(source), 24)
                for name in ['opening.mp4', 'preview.mp4']:
                    path = self.folder / name
                    self.assertEqual(packets(path), source)
                    streams = pipeline.probe_video(path, 'ffprobe')['streams']
                    self.assertEqual(streams[0]['codec_tag_string'], tag)
                    self.assertEqual([s['codec_name'] for s in streams[1:]], ['aac'] * (2 if name == 'preview.mp4' else 1))
                    path.unlink()

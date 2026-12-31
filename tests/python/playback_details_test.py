from pathlib import Path
import unittest
from unittest.mock import patch
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import pipeline


class Chapters(unittest.TestCase):
    def test_uses_timebase_and_skips_invalid_rows(self):
        payload = b';FFMETADATA1\n[CHAPTER]\nTIMEBASE=1/1000\nSTART=200\nEND=1000\ntitle=OP\n[CHAPTER]\nTIMEBASE=1/0\nSTART=0\nEND=1\n'
        with patch.object(pipeline, 'run_media', return_value=payload) as run:
            result = pipeline.chapter_list('film.mp4', 'ffmpeg')
        self.assertEqual(result, [{'title':'OP','start':.2,'end':1}])
        self.assertIn('file,pipe', run.call_args.args[0])

    def test_optional_chapter_failure_does_not_hide_audio(self):
        with patch.object(pipeline, 'run_media', side_effect=ValueError()):
            data = pipeline.playback_details('video', {'streams':[{'codec_type':'audio'}]}, 'ffmpeg')
        self.assertEqual(data['chapters'], [])
        self.assertEqual(len(data['tracks']), 1)

    def test_hdr10_and_hlg_are_detected_and_only_transcodes_map_to_sdr(self):
        for transfer in ('smpte2084','arib-std-b67'):
            stream = {'codec_type':'video','codec_name':'hevc','pix_fmt':'yuv420p10le','color_transfer':transfer}
            with patch.object(pipeline, 'chapter_list', return_value=[]):
                details = pipeline.playback_details('x.mkv', {'streams':[stream]}, 'ffmpeg')
            self.assertIn('HDR', details['dynamicRange'])
            self.assertEqual(details['pixelFormat'], 'yuv420p10le')
            self.assertIn('tonemap=', ' '.join(pipeline.compatibility_filters(stream)))
        self.assertNotIn('tonemap', ' '.join(pipeline.compatibility_filters({'pix_fmt':'yuv420p10le'})))

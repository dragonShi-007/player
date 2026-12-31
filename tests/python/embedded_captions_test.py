import importlib.util
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

WORKER = Path(__file__).resolve().parents[2] / 'worker'
spec = importlib.util.spec_from_file_location('captions_pipeline', WORKER / 'pipeline.py')
pipeline = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pipeline)


class CaptionsTest(unittest.TestCase):
    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg required')
    def test_desktop_extracts_real_mkv_mp4_including_pyav(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            command = ['ffmpeg', '-v', 'error', '-f', 'lavfi', '-i', 'color=s=160x90:d=2']
            for i, text in enumerate(['A short test.', '简短测试。', 'A short test.\n简短测试。']):
                source = root / f'{i}.srt'
                source.write_text('1\n00:00:00,250 --> 00:00:01,500\n' + text + '\n', encoding='utf8')
                command.extend(['-i', str(source)])
            for ext, codec in [('mkv', 'ass'), ('mp4', 'mov_text')]:
                media = root / ('视频.' + ext)
                subprocess.run(command + ['-map', '0:v', '-map', '1:s', '-map', '2:s', '-map', '3:s',
                                           '-c:v', 'libx264', '-c:s', codec, '-metadata:s:s:0', 'language=eng',
                                           '-metadata:s:s:1', 'language=chi', str(media)], check=True)
                for portable in ([False, True] if importlib.util.find_spec('av') else [False]):
                    with self.subTest(ext=ext, portable=portable):
                        subprocess.run([
                            sys.executable, str(WORKER / 'pipeline.py'), '--embedded-captions', '--input', str(media),
                            '--directory', str(root), *(['--portable'] if portable else [])], check=True)
                        data = json.loads((root / 'tracks.json').read_text(encoding='utf8'))
                        (root / 'tracks.json').unlink()
                        self.assertEqual(data['skipped'], 0)
                        self.assertEqual(len(data['tracks']), 3)
                        self.assertEqual(data['tracks'][1]['language'], 'chi')
                        cue = data['tracks'][2]['cues'][0]
                        self.assertAlmostEqual(cue['start'], 0.25, delta=0.02)
                        self.assertEqual(cue['text'], 'A short test.\n简短测试。')

    def test_retry_one_row_preserves_existing_and_other_pending_rows(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            args = SimpleNamespace(directory=temp, translation_model='local', transcript_only=True,
                                   ollama_url='unused', plan={}, segment_id=2)
            rows = [dict(id=i, start=i, end=i + 1, text=str(i), language='en', zh=zh)
                    for i, zh in enumerate(['已有译文', '', ''])]
            pipeline.write_json(root / 'subtitle-progress.json', {'language':'mixed', 'segments':rows})
            with patch.object(pipeline, 'validate_local_model'), patch.object(pipeline, 'translated_batch',
                    side_effect=lambda batch, *_: [{**batch[0], 'zh':'补译'}]) as translate:
                pipeline.translate_captions(args)
                self.assertEqual([c.args[0][0]['id'] for c in translate.call_args_list], [2])
            saved = json.loads((root / 'transcript.json').read_text(encoding='utf8'))
            self.assertTrue(saved['partial'])
            self.assertEqual([r['zh'] for r in saved['segments']], ['已有译文', '', '补译'])

    def test_only_missing_chinese_sent_to_translator_without_whisper(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            args = SimpleNamespace(directory=temp, translation_model='local', transcript_only=True,
                                   ollama_url='unused', plan={})
            rows = [{'id': i, 'text': text, 'en': text, 'zh': zh, 'start': i, 'end': i + 1}
                    for i, (text, zh) in enumerate([('First', '已有译文'), ('Second', '')])]
            checkpoint = root / 'subtitle-progress.json'
            pipeline.write_json(checkpoint, {'language': 'en', 'origin': 'embedded', 'segments': rows})
            with patch.object(pipeline, 'validate_local_model'), patch.object(pipeline, 'translated_batch',
                    side_effect=lambda batch, *_: [{**batch[0], 'zh': '补译'}]) as translate:
                pipeline.translate_captions(args)
                self.assertEqual([call.args[0][0]['text'] for call in translate.call_args_list], ['Second'])
                data = json.loads((root / 'transcript.json').read_text(encoding='utf8'))
                self.assertEqual([s['zh'] for s in data['segments']], ['已有译文', '补译'])
                self.assertFalse(data['partial'])
            with patch.object(pipeline, 'validate_local_model') as validate, patch.object(pipeline, 'translated_batch') as translate:
                pipeline.translate_captions(args)
                validate.assert_not_called()
                translate.assert_not_called()

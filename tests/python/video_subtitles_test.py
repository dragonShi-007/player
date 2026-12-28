"""Run directly or through node --test. No model downloads or generated audio."""
import importlib.util
import io
import json
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest
import sys
from types import SimpleNamespace
from unittest.mock import patch

spec = importlib.util.spec_from_file_location('local_subtitle_pipeline', Path(__file__).resolve().parents[2] / 'worker/pipeline.py')
module = importlib.util.module_from_spec(spec)
spec.loader.exec_module(module)


class SubtitleTests(unittest.TestCase):
    def test_recognition_is_published_before_next_window_and_matches_final_timeline(self):
        for audio_only, language in ((False, 'ja'), (True, 'en'), (True, 'yue'), (False, 'zh')):
            with self.subTest(audio_only=audio_only, language=language), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary)
                (directory / 'clip.mp4').write_bytes(b'media')
                (directory / 'model.bin').write_bytes(b'model')
                events, previews = [], []

                def recognize():
                    yield SimpleNamespace(start=29, end=30.3, text=' A ', words=[
                        SimpleNamespace(start=29.1, end=30.2, word=' A')])
                    self.assertEqual(events, ['preview'])
                    self.assertFalse((directory / 'subtitle-progress.json').exists())
                    yield SimpleNamespace(start=29, end=30.3, text='A', words=[])
                    yield SimpleNamespace(start=30.3, end=30.5, text=' ', words=[])
                    yield SimpleNamespace(start=30.2, end=31.5, text='B', words=[
                        SimpleNamespace(start=30.2, end=31, word='B')])
                    self.assertEqual(events, ['preview', 'preview'])
                    # Preserve a genuine repeated phrase after a long pause.
                    yield SimpleNamespace(start=59.8, end=62, text='B', words=[])

                def record(stage, _percent, _detail, **extra):
                    if 'recognition' in extra:
                        self.assertEqual(stage, 'transcribing')
                        self.assertEqual(extra['recognition']['language'], language)
                        previews.append(extra['recognition']['segment'])
                        events.append('preview')
                    if stage == 'extracted':
                        events.append('extracted')
                    if 'translation' in extra:
                        events.append(extra['translation']['id'])

                def translate(_):
                    self.assertFalse(module.is_chinese(language))
                    self.assertEqual(events[:4], ['preview'] * 3 + ['extracted'])
                    return {'message': {'content': '{"zh":"译文"}'}}

                info = {'streams': [{'codec_type': 'audio'}, {'codec_type': 'video'}], 'format': {'duration': 61}}
                modules = {'embedded': SimpleNamespace(probe=lambda _: info),
                           'faster_whisper.audio': SimpleNamespace(decode_audio=lambda media: media.read())}
                args = SimpleNamespace(directory=temporary, input='clip.mp4', prepare_only=False, portable=True,
                                       transcript_only=True, audio_only=audio_only, language='auto', whisper_model=temporary,
                                       device='cpu', translation_model='local:test', ollama_url=translate)
                with patch.dict(sys.modules, modules), patch.object(module, 'emit', side_effect=record), \
                        patch.object(module, 'transcribe', return_value=(recognize(), SimpleNamespace(language=language), False)):
                    module.process(args)
                expected = ['preview'] * 3
                if not module.is_chinese(language):
                    expected += ['extracted', 0, 1, 2]
                self.assertEqual(events, expected)
                self.assertEqual([(r['id'], r['start'], r['end']) for r in previews],
                                 [(0, 29, 30.3), (1, 30.3, 31.5), (2, 59.8, 61)])
                self.assertEqual(previews[1]['words'][0]['start'], 30.3)
                final = module.read_checkpoint(directory / 'transcript.json')['segments']
                self.assertEqual(previews, [{k: r[k] for k in ('id', 'start', 'end', 'text', 'words')} for r in final])

    def test_large_recognition_event_falls_back_to_sentence_timing_only_in_preview(self):
        words = [SimpleNamespace(start=i / 100, end=(i + 1) / 100, word='字') for i in range(2000)]
        sentence = SimpleNamespace(start=0, end=20, text='字' * len(words), words=words)
        output = io.StringIO()
        with patch.object(sys, 'stdout', output):
            rows = module.recognition_rows([sentence], 21, 'zh', 10, True)
        self.assertLess(len(output.getvalue().encode()), 128 * 1024)
        preview = json.loads(output.getvalue())['recognition']['segment']
        self.assertEqual(preview['words'], [])
        self.assertEqual(preview['text'], sentence.text)
        self.assertEqual(len(rows[0]['words']), 2000)
        with patch.object(module, 'emit') as progress:
            module.recognition_rows([sentence], 21, 'zh', 10, False)
        self.assertNotIn('recognition', progress.call_args.kwargs)

    def test_audio_only_lyrics_accept_audio_without_video_and_keep_chinese_untranslated(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'music.mp3'
            source.write_bytes(b'music')
            model = directory / 'model'
            model.mkdir()
            (model / 'model.bin').write_bytes(b'model')
            info = {'streams': [{'codec_type': 'audio'}], 'format': {'duration': 8}}
            sentence = SimpleNamespace(start=0.2, end=1.8, text='你好。', words=[])

            class Recognizer:
                def __init__(self, *args, **kwargs):
                    pass

                def transcribe(self, samples, **kwargs):
                    return iter([sentence]), SimpleNamespace(language='zh')

            args = SimpleNamespace(directory=temporary, input='music.mp3', prepare_only=False, portable=True,
                                   transcript_only=True, audio_only=True, language='auto', whisper_model=str(model),
                                   device='cpu', translation_model='', ollama_url=None)
            modules = {'embedded': SimpleNamespace(probe=lambda source: info),
                       'faster_whisper': SimpleNamespace(WhisperModel=Recognizer),
                       'faster_whisper.audio': SimpleNamespace(decode_audio=lambda media: media.read())}
            with patch.dict(sys.modules, modules), patch.object(module, 'emit'), \
                    patch.object(module, 'validate_local_model', side_effect=AssertionError('中文不应翻译')):
                module.process(args)
            transcript = json.loads((directory / 'transcript.json').read_text(encoding='utf8'))
            self.assertEqual(transcript['segments'][0]['zh'], '你好。')
            self.assertEqual(transcript['segments'][0]['en'], '')

    def test_lyrics_skip_speech_detection_but_video_subtitles_keep_it(self):
        for audio_only in (True, False):
            with self.subTest(audio_only=audio_only), tempfile.TemporaryDirectory() as temporary:
                directory = Path(temporary)
                (directory / 'clip.mp4').write_bytes(b'media')
                model = directory / 'model'
                model.mkdir()
                (model / 'model.bin').write_bytes(b'model')
                info = {'streams': [{'codec_type': 'audio'}, {'codec_type': 'video'}], 'format': {'duration': 8}}
                sentence = SimpleNamespace(start=0.2, end=1.8, text='你好。', words=[])
                options = {}

                class Recognizer:
                    def __init__(self, *args, **kwargs):
                        pass

                    def transcribe(self, samples, **kwargs):
                        options.update(kwargs)
                        return iter([sentence]), SimpleNamespace(language='zh')

                args = SimpleNamespace(directory=temporary, input='clip.mp4', prepare_only=False, portable=True,
                                       transcript_only=True, audio_only=audio_only, language='auto', whisper_model=str(model),
                                       device='cpu', translation_model='', ollama_url=None)
                modules = {'embedded': SimpleNamespace(probe=lambda source: info),
                           'faster_whisper': SimpleNamespace(WhisperModel=Recognizer),
                           'faster_whisper.audio': SimpleNamespace(decode_audio=lambda media: media.read())}
                with patch.dict(sys.modules, modules), patch.object(module, 'emit'), \
                        patch.object(module, 'validate_local_model'), \
                        patch.object(module, 'translate_rows', side_effect=lambda rows, *a, **k: [{**row, 'zh': row['text'], 'en': ''} for row in rows]), \
                        patch.object(module, 'finish_subtitles'):
                    module.process(args)
                self.assertEqual(options['vad_filter'], not audio_only)

    def test_audio_only_english_lyrics_translate_without_video_stream(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / 'music.mp3').write_bytes(b'music')
            model = directory / 'model'
            model.mkdir()
            (model / 'model.bin').write_bytes(b'model')
            info = {'streams': [{'codec_type': 'audio'}], 'format': {'duration': 8}}
            sentence = SimpleNamespace(start=0.2, end=1.8, text='Hello.', words=[])

            class Recognizer:
                def __init__(self, *args, **kwargs):
                    pass

                def transcribe(self, samples, **kwargs):
                    return iter([sentence]), SimpleNamespace(language='en')

            args = SimpleNamespace(directory=temporary, input='music.mp3', prepare_only=False, portable=True,
                                   transcript_only=True, audio_only=True, language='auto', whisper_model=str(model),
                                   device='cpu', translation_model='local:test', ollama_url=lambda body: {
                                       'message': {'content': '{"zh":"你好。"}'}})
            modules = {'embedded': SimpleNamespace(probe=lambda source: info),
                       'faster_whisper': SimpleNamespace(WhisperModel=Recognizer),
                       'faster_whisper.audio': SimpleNamespace(decode_audio=lambda media: media.read())}
            with patch.dict(sys.modules, modules), patch.object(module, 'emit'):
                module.process(args)
            transcript = json.loads((directory / 'transcript.json').read_text(encoding='utf8'))
            self.assertEqual(transcript['segments'][0]['en'], 'Hello.')
            self.assertEqual(transcript['segments'][0]['zh'], '你好。')

    def test_portable_pipeline_uses_local_decoder_and_chat_without_ollama_or_ffmpeg(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / '电影.mp4').write_bytes(b'movie')
            (directory / 'model.bin').write_bytes(b'model')
            info = {'streams': [{'codec_type': 'video'}, {'codec_type': 'audio'}], 'format': {'duration': 2}}
            sentence = SimpleNamespace(start=0.1, end=1.8, text='Hello.', words=[])
            def chat(body):
                self.assertEqual(body['format']['required'], ['zh'])
                return {'message': {'content': '{"zh":"你好。"}'}}
            class Recognizer:
                def __init__(self, *args, **kwargs):
                    pass

                def transcribe(self, samples, **kwargs):
                    if samples != b'movie':
                        raise AssertionError('解码结果未传入语音引擎')
                    return iter([sentence]), SimpleNamespace(language='en')
            args = SimpleNamespace(directory=temporary, input='电影.mp4', prepare_only=False, portable=True,
                                   transcript_only=True, language='auto', whisper_model=temporary, device='cpu',
                                   translation_model='local:qwen2.5-1.5b', ollama_url=chat)
            modules = {'embedded': SimpleNamespace(probe=lambda source: info),
                       'faster_whisper': SimpleNamespace(WhisperModel=Recognizer),
                       'faster_whisper.audio': SimpleNamespace(decode_audio=lambda media: media.read())}
            with patch.dict(sys.modules, modules), patch.object(module, 'emit'), \
                    patch.object(module, 'run_media', side_effect=AssertionError('不应调用 FFmpeg')), \
                    patch.object(module.urllib.request, 'build_opener', side_effect=AssertionError('不应联网')):
                module.process(args)
            transcript = json.loads((directory / 'transcript.json').read_text(encoding='utf8'))
            self.assertEqual(transcript['segments'][0]['zh'], '你好。')

    def test_transcript_only_reads_selected_video_without_copying_or_reencoding(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / 'original.mp4'
            source.write_bytes(b'unchanged')
            directory = Path(temporary) / 'job'
            directory.mkdir()
            args = SimpleNamespace(directory=str(directory), input=str(source), prepare_only=False,
                                   transcript_only=True, ffprobe='ffprobe', extract_subtitles=True,
                                   subtitle_track=0, companion_track=None, subtitle_language='bilingual', ffmpeg='ffmpeg')
            info = {'streams': [{'codec_type': 'video'}, {'codec_type': 'subtitle', 'codec_name': 'mov_text'}], 'format': {'duration': 2}}
            cues = [{'start': 0.1, 'end': 1.8, 'text': '你好。\nHello.'}]
            with patch.object(module, 'probe_video', return_value=info), patch.object(module, 'read_subtitle_track', return_value=cues), \
                    patch.object(module, 'prepare_video') as prepare, patch.object(module, 'mux_subtitles') as mux:
                module.process(args)
                prepare.assert_not_called()
                mux.assert_not_called()
                self.assertEqual(source.read_bytes(), b'unchanged')
                self.assertTrue((directory / 'transcript.json').exists())
                args.transcript_only = False
                with self.assertRaisesRegex(ValueError, '找不到'):
                    module.process(args)

    def test_frame_pipe_handles_consecutive_pngs_and_rejects_truncated_frames(self):
        png = b'\x89PNG\r\n\x1a\n' + (0).to_bytes(4, 'big') + b'IEND' + b'\x00' * 4
        stream = io.BytesIO(png * 2)
        self.assertEqual(module.read_png_frame(stream), png)
        self.assertEqual(module.read_png_frame(stream), png)
        self.assertIsNone(module.read_png_frame(stream))
        for invalid in [png[:-1], b'not PNG', png[:8] + (40 * 1024 * 1024).to_bytes(4, 'big') + b'IDAT']:
            with self.assertRaises(ValueError):
                module.read_png_frame(io.BytesIO(invalid))
    def test_audio_selection_maps_only_selected_track_and_channel_for_playback(self):
        streams = [{'codec_type': 'audio', 'channels': 2}, {'codec_type': 'audio', 'channels': 1}]
        args = SimpleNamespace(audio_options=json.dumps({'keep': [0, 1], 'selected': 0, 'channel': 'right'}))
        selection = module.audio_options(args, streams)
        info = {'streams': [{'codec_type': 'video', 'codec_name': 'h264', 'pix_fmt': 'yuv420p'}, *streams], 'format': {'duration': 2}}
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            def render(command, *_):
                Path(command[-1]).write_bytes(b'preview')
            with patch.object(module, 'run_media', side_effect=render) as run:
                module.prepare_video(directory / 'source.mp4', directory, 'ffmpeg', selection, info=info)
            command = run.call_args.args[0]
            self.assertIn('0:a:0', command)
            self.assertIn('pan=stereo|c0=c1|c1=c1', command)
            self.assertNotIn('0:a:1', command)
            self.assertEqual(command[command.index('-c:v') + 1], 'copy')
            with patch.object(module, 'run_media', side_effect=render) as run:
                module.prepare_video(directory / 'source.mp4', directory, 'ffmpeg', {'keep': [], 'selected': None, 'channel': 'all'}, info=info)
            self.assertIn('-an', run.call_args.args[0])
        for value in [{'keep': [2], 'selected': 2}, {'keep': [0, 0], 'selected': 0}, {'keep': [1], 'selected': 1, 'channel': 'left'}]:
            args.audio_options = json.dumps(value)
            with self.assertRaises(ValueError):
                module.audio_options(args, streams)

    def test_video_audio_tracks_are_labeled_and_compatibility_playback_maps_the_selected_track(self):
        info = {'streams': [
            {'codec_type': 'video'},
            {'codec_type': 'audio', 'channels': 2, 'tags': {'language': 'eng', 'title': 'Commentary'}},
            {'codec_type': 'audio', 'channels': 6, 'tags': {'language': 'jpn'}},
        ], 'format': {'duration': 10}}
        self.assertEqual(module.video_audio_tracks(info), [
            {'index': 0, 'label': 'Commentary · eng · 2 声道'},
            {'index': 1, 'label': 'jpn · 6 声道'},
        ])
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'movie.mkv'
            source.write_bytes(b'video')
            args = SimpleNamespace(input=str(source), directory=temporary, ffmpeg='ffmpeg', ffprobe='ffprobe',
                                   force_transcode=False, audio_track=1)
            with patch.object(module, 'probe_video', return_value=info), \
                    patch.object(module, 'prepare_video', return_value={'file': 'preview.mp4'}) as prepare, \
                    patch.object(module, 'emit'):
                module.compatible_playback(args)
            selection = prepare.call_args.args[3]
            self.assertEqual(selection, {'keep': [0, 1], 'selected': 1, 'channel': 'all'})
            self.assertFalse(prepare.call_args.kwargs['force'])

    def test_video_audio_track_listing_uses_portable_probe(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / '片源.mkv'
            source.write_bytes(b'video')
            args = SimpleNamespace(input=str(source), portable=True)
            info = {'streams': [{'codec_type': 'audio', 'tags': {'title': '日本語'}}]}
            output = io.StringIO()
            with patch.dict(sys.modules, {'embedded': SimpleNamespace(probe=lambda path, playback: info)}), \
                    patch('sys.stdout', output):
                module.list_video_audio_tracks(args)
            self.assertEqual(json.loads(output.getvalue()), [{'index': 0, 'label': '日本語'}])

    def test_desktop_transcription_and_retry_follow_the_selected_audio_track(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / '双语 视频.mkv'
            source.write_bytes(b'video')
            (directory / 'model.bin').write_bytes(b'model')
            args = SimpleNamespace(directory=temporary, input=str(source), prepare_only=False, portable=True,
                                   transcript_only=True, audio_track=1, language='auto', whisper_model=temporary,
                                   device='cpu', translation_model='local:test',
                                   ollama_url=lambda body: {'message': {'content': '{"zh":"第二条"}'}})
            info = {'streams': [{'codec_type': kind} for kind in ['video', 'audio', 'subtitle', 'audio']],
                    'format': {'duration': 2}}
            calls = []
            class Recognizer:
                def __init__(self, *args, **kwargs):
                    pass

                def transcribe(self, samples, **kwargs):
                    calls.append(samples)
                    return [SimpleNamespace(start=0, end=1, text='Second', words=[])], SimpleNamespace(language='en')

            decoder = SimpleNamespace(probe=lambda path: info, decode_track=lambda path, index: (path, index))
            with patch.dict(sys.modules, {'embedded': decoder, 'faster_whisper': SimpleNamespace(WhisperModel=Recognizer)}), \
                    patch.object(module, 'emit'):
                module.process(args)
                self.assertEqual(calls, [(source, 1)])
                args.retry_translations = True
                module.process(args)
                self.assertEqual(len(calls), 1)
                args.audio_track = 0
                with self.assertRaisesRegex(ValueError, '音轨已变更'):
                    module.process(args)
                for invalid in [-1, 2, True]:
                    args.audio_track = invalid
                    with self.assertRaisesRegex(ValueError, '音轨不存在'):
                        module.process(args)

    @unittest.skipUnless(shutil.which('ffmpeg') and importlib.util.find_spec('av') and importlib.util.find_spec('numpy'),
                         '需要 FFmpeg 和内置引擎的 PyAV、NumPy')
    def test_real_portable_decoder_uses_audio_stream_index_and_resamples(self):
        with patch.object(sys, 'path', [str(Path(module.__file__).parent), *sys.path]):
            from embedded import decode_track
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / '双音轨 #100%.mkv'
            # 两条不同时长的静音轨道，使用非音频流验证按音轨序号而非全局序号读取。
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=s=64x64:d=1',
                            '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo:d=0.25',
                            '-f', 'lavfi', '-i', 'anullsrc=r=44100:cl=stereo:d=1',
                            '-map', '0:v', '-map', '1:a', '-map', '2:a', '-c:v', 'ffv1', '-c:a', 'pcm_s16le', source],
                           check=True)
            self.assertEqual(decode_track(source, 0).shape, (4000,))
            samples = decode_track(source, 1)
            self.assertEqual(samples.shape, (16000,))
            self.assertEqual(str(samples.dtype), 'float32')

    def test_subtitle_extraction_preserves_overlapping_dialogue_and_strips_markup(self):
        srt = '1\n00:00:00,200 --> 00:00:01,500\n<i>Hello.</i>\n\n2\n00:00:00,800 --> 00:00:02,000\n你好 &amp; 欢迎\n\n3\n00:00:03,000 --> 00:00:04,000\nNext.\n'
        with patch.object(module, 'run_media', return_value=srt.encode()) as run:
            rows = module.read_subtitle_track(Path('/tmp/source.mkv'), 1, 'ffmpeg', 3.5)
        self.assertEqual(rows, [{'start': 0.2, 'end': 2, 'text': 'Hello.\n你好 & 欢迎'}, {'start': 3, 'end': 3.5, 'text': 'Next.'}])
        self.assertIn('0:s:1', run.call_args.args[0])

    def test_existing_bilingual_and_paired_subtitles_do_not_need_models_or_speech(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            raw = [{'start': 0, 'end': 2, 'text': '我们需要帮助。\nWe need help.'}]
            args = SimpleNamespace(subtitle_track=0, subtitle_language='bilingual', companion_track=None, ffmpeg='ffmpeg')
            with patch.object(module, 'read_subtitle_track', return_value=raw), patch.object(module, 'validate_local_model') as model:
                module.embedded_rows(Path('source.mkv'), directory, args, 3)
                model.assert_not_called()
            data = json.loads((directory / 'transcript.json').read_text())
            self.assertEqual(data['origin'], 'embedded')
            self.assertEqual(data['segments'][0]['en'], 'We need help.')
            self.assertEqual(data['segments'][0]['zh'], '我们需要帮助。')
            self.assertEqual(data['segments'][0]['words'], [])
            args.subtitle_language, args.companion_track = 'en', 1
            english = [{'start': 0.1, 'end': 1.9, 'text': 'We need help.'}]
            chinese = [{'start': 0.15, 'end': 1.8, 'text': '我们需要帮助。'}]
            with patch.object(module, 'read_subtitle_track', side_effect=[english, chinese]), patch.object(module, 'validate_local_model') as model:
                module.embedded_rows(Path('source.mkv'), directory, args, 3)
                model.assert_not_called()
            data = json.loads((directory / 'transcript.json').read_text())
            self.assertEqual(data['language'], 'en')
            self.assertEqual(data['segments'][0]['zh'], '我们需要帮助。')
            self.assertEqual(data['segments'][0]['start'], 0.1)
            with patch.object(module, 'read_subtitle_track', side_effect=[english, [{'start': 2, 'end': 3, 'text': '无对应字幕'}]]):
                with self.assertRaisesRegex(ValueError, '未能完整对齐'):
                    module.embedded_rows(Path('source.mkv'), directory, args, 3)

    def test_single_subtitle_track_translates_without_loading_whisper(self):
        with tempfile.TemporaryDirectory() as temporary:
            args = SimpleNamespace(subtitle_track=0, subtitle_language='en', companion_track=None, ffmpeg='ffmpeg', ollama_url='http://127.0.0.1:11434', translation_model='qwen:local')
            raw = [{'start': 0.1, 'end': 1.8, 'text': 'Hello.'}]
            with patch.object(module, 'read_subtitle_track', return_value=raw), patch.object(module, 'validate_local_model') as model, \
                    patch.object(module, 'translated_batch', side_effect=lambda batch, *_: [{**row, 'en': row['text'], 'zh': '你好。'} for row in batch]) as translate:
                module.embedded_rows(Path('source.mkv'), Path(temporary), args, 2)
            model.assert_called_once()
            translate.assert_called_once()
            data = json.loads((Path(temporary) / 'transcript.json').read_text())
            self.assertEqual(data['segments'][0]['zh'], '你好。')

    def test_ocr_merges_duplicate_frames_but_preserves_gaps_and_sentence_changes(self):
        frames = [{'time': 0, 'text': ''}, {'time': 0.5, 'text': '你好。\nHello.'}, {'time': 1, 'text': '你好。\nHello.'},
                  {'time': 1.5, 'text': ''}, {'time': 2, 'text': '谢谢。\nThanks.'}, {'time': 2.5, 'text': '谢谢。\nThanks.'},
                  {'time': 3, 'text': '再见。\nBye.'}]
        rows = module.ocr_frames_to_rows(frames, 3.4, 0.5)
        self.assertEqual(rows, [{'start': 0.5, 'end': 1.5, 'text': '你好。\nHello.'},
                                {'start': 2, 'end': 3, 'text': '谢谢。\nThanks.'}, {'start': 3, 'end': 3.4, 'text': '再见。\nBye.'}])
        with tempfile.TemporaryDirectory() as temporary:
            args = SimpleNamespace(ocr_subtitles=True, subtitle_language='bilingual', companion_track=None)
            with patch.object(module, 'read_ocr_subtitles', return_value=rows), patch.object(module, 'validate_local_model') as model:
                module.embedded_rows(Path('source.mp4'), Path(temporary), args, 3.4)
                model.assert_not_called()
            data = json.loads((Path(temporary) / 'transcript.json').read_text())
            self.assertEqual(data['origin'], 'ocr')
            self.assertEqual(data['segments'][2]['en'], 'Bye.')
        with self.assertRaises(ValueError):
            module.ocr_frames_to_rows([{'time': 0, 'text': ''}], 1, 0.5)

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_extract_actual_mp4_soft_subtitles_without_models_or_new_subtitle_tracks(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=160x90:d=2',
                            '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-y', str(directory / 'preview.mp4')], check=True)
            module.write_subtitles([{'start': 0.2, 'end': 1.8, 'zh': '你好。', 'en': 'Hello.'}], directory)
            module.mux_subtitles(directory, 'ffmpeg')
            shutil.copyfile(directory / 'subtitled.mp4', directory / 'source.mp4')
            args = SimpleNamespace(directory=str(directory), input='source.mp4', prepare_only=False,
                                   extract_subtitles=True, subtitle_track=2, companion_track=None, subtitle_language='bilingual',
                                   ffmpeg='ffmpeg', ffprobe='ffprobe', no_subtitle_mux=True)
            with patch.object(module, 'validate_local_model') as model:
                module.process(args)
                model.assert_not_called()
            data = json.loads((directory / 'transcript.json').read_text())
            self.assertEqual(data['segments'][0]['en'], 'Hello.')
            self.assertAlmostEqual(data['segments'][0]['start'], 0.2)
            self.assertFalse((directory / 'subtitled.mp4').exists())
            streams = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-of', 'json', str(directory / 'preview.mp4')]))['streams']
            self.assertEqual([stream['codec_type'] for stream in streams], ['video'])
            self.assertTrue((directory / 'source.mp4').is_file())

    def test_word_timestamps_are_clamped_without_inventing_missing_timing(self):
        rows = module.normalize_segments([{'start': 0, 'end': 2, 'text': 'We need help.', 'words': [
            {'text': ' We', 'start': -0.1, 'end': 0.3},
            {'text': ' need', 'start': 0.4, 'end': 0.8},
            {'text': ' invented', 'start': 0.8, 'end': 1},
            {'text': ' help.', 'start': 1, 'end': 3},
        ]}, {'start': 3, 'end': 4, 'text': 'No timestamps.'}], 4)
        self.assertEqual([(w['text'], w['start'], w['end']) for w in rows[0]['words']],
                         [('We', 0, 0.3), ('need', 0.4, 0.8), ('help.', 1, 2)])
        self.assertEqual(rows[0]['words'][2]['offset'], 8)
        self.assertEqual(rows[1]['words'], [])

    def test_process_requests_real_word_timestamps_and_persists_source_language(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            (directory / 'source.mp4').write_text('fixture')
            (directory / 'model.bin').write_text('fixture')
            (directory / 'preview.mp4').write_text('fixture')
            args = SimpleNamespace(directory=str(directory), input='source.mp4', prepare_only=False,
                                   ffmpeg='ffmpeg', ffprobe='ffprobe', whisper_model=str(directory),
                                   translation_model='qwen:local', ollama_url='http://127.0.0.1:11434',
                                   device='cpu', language='en')
            word = SimpleNamespace(word=' Hello.', start=0.2, end=1.0)
            segment = SimpleNamespace(start=0, end=1.5, text=' Hello.', words=[word])
            calls = []
            class Recognizer:
                def __init__(self, *args, **kwargs):
                    self.kwargs = kwargs
                def transcribe(self, *args, **kwargs):
                    calls.append(kwargs)
                    return iter([segment]), SimpleNamespace(language='zh')
            info = json.dumps({'streams': [{'codec_type': 'video'}, {'codec_type': 'audio'}], 'format': {'duration': 2}}).encode()
            with patch.dict(sys.modules, {'faster_whisper': SimpleNamespace(WhisperModel=Recognizer)}), \
                    patch.object(module, 'run_media', return_value=info), \
                    patch.object(module, 'validate_local_model'), patch.object(module, 'emit'), \
                    patch.object(module, 'mux_subtitles'), \
                    patch.object(module, 'translated_batch', side_effect=lambda batch, *_: [{**row, 'en': row['text'], 'zh': '你好。'} for row in batch]):
                module.process(args)
                module.process(args)
            self.assertEqual(len(calls), 1, '翻译重试复用已经识别的文本与词级时间，不再次加载语音模型')
            self.assertTrue(calls[0]['word_timestamps'])
            transcript = json.loads((directory / 'transcript.json').read_text())
            self.assertEqual(transcript['version'], 3)
            self.assertEqual(transcript['language'], 'en')
            self.assertEqual(transcript['segments'][0]['words'][0]['text'], 'Hello.')
            self.assertEqual(transcript['segments'][0]['en'], 'Hello.')

    def test_timeline_clamping_and_caption_escaping(self):
        rows = module.normalize_segments([
            {'start': -1, 'end': 1.5, 'text': '  first\nline '},
            {'start': 1, 'end': 3, 'text': 'second'},
            {'start': 3, 'end': 20, 'text': 'last'},
            {'start': 6, 'end': 9, 'text': 'outside'},
        ], 5)
        self.assertEqual([(row['start'], row['end']) for row in rows], [(0, 1.5), (1.5, 3), (3, 5)])
        self.assertEqual(module.timestamp(59.9996), '00:01:00,000')
        self.assertEqual(module.timestamp(3600.001, True), '01:00:00.001')
        with self.assertRaises(ValueError):
            module.normalize_segments([{'start': float('nan'), 'end': 1, 'text': 'bad'}], 2)
        with tempfile.TemporaryDirectory() as directory:
            module.write_subtitles([{'start': 0.2, 'end': 1.5, 'zh': '你好 <script>', 'en': 'Hello & welcome'}], directory)
            bilingual = (Path(directory) / 'bilingual.srt').read_text()
            self.assertIn('00:00:00,200 --> 00:00:01,500\n你好 <script>\nHello & welcome', bilingual)
            vtt = (Path(directory) / 'bilingual.vtt').read_text()
            self.assertTrue(vtt.startswith('WEBVTT\n'))
            self.assertIn('&lt;script&gt;', vtt)
            self.assertIn('&amp; welcome', vtt)

    def test_offline_model_boundaries(self):
        for url in ['https://remote.invalid', 'http://localhost:11434', 'http://127.0.0.1:11434/proxy', 'http://user:pass@127.0.0.1:11434']:
            with self.assertRaises(ValueError):
                module.local_ollama_url(url)
        self.assertEqual(module.local_ollama_url('http://127.0.0.1:11434/'), 'http://127.0.0.1:11434')
        with patch.object(module, 'ollama_request') as request:
            with self.assertRaises(ValueError):
                module.validate_local_model('http://127.0.0.1:11434', 'qwen:cloud')
            request.assert_not_called()
        with patch.object(module, 'ollama_request', side_effect=[{'models': [{'name': 'qwen:local'}]}, {'model_info': {}, 'remote_host': 'https://remote.invalid'}]):
            with self.assertRaises(ValueError):
                module.validate_local_model('http://127.0.0.1:11434', 'qwen:local')

    def test_translation_preserves_source_and_validates_ids(self):
        rows = [{'id': 7, 'start': 0, 'end': 1, 'text': 'Keep original.'}]
        response = {'message': {'content': json.dumps({'translations': [{'id': 7, 'zh': '保留原文。', 'en': 'Wrong rewrite'}]})}}
        with patch.object(module, 'ollama_request', return_value=response):
            result = module.translated_batch(rows, 'en', 'http://127.0.0.1:11434', 'qwen:local')
        self.assertEqual(result[0]['en'], 'Keep original.')
        self.assertEqual(result[0]['zh'], '保留原文。')
        self.assertEqual((result[0]['start'], result[0]['end']), (0, 1))
        response['message']['content'] = '{"translations":[{"id":8,"zh":"错误","en":"wrong"}]}'
        with patch.object(module, 'ollama_request', return_value=response) as request:
            with self.assertRaises(ValueError):
                module.translated_batch(rows, 'en', 'http://127.0.0.1:11434', 'qwen:local')
            self.assertEqual(request.call_count, 2)

    def test_single_sentence_translation_needs_only_missing_language_and_repairs_truncated_reply(self):
        row = {'id': 17, 'start': 10, 'end': 12, 'text': 'Keep original.', 'words': [{'text': 'Keep', 'start': 10, 'end': 10.5}]}
        replies = [
            {'message': {'content': '{"zh":"'}, 'done_reason': 'length'},
            {'message': {'content': '```json\n{"zh":"保留原文。"}\n```'}},
        ]
        with patch.object(module, 'ollama_request', side_effect=replies) as request:
            result = module.translated_batch([row], 'en', 'http://127.0.0.1:11434', 'qwen:local')[0]
        self.assertEqual(result, {**row, 'zh': '保留原文。', 'en': row['text']})
        first, second = [call.args[2] for call in request.call_args_list]
        self.assertEqual(first['format']['required'], ['zh'])
        self.assertNotIn('id', first['format']['properties'])
        self.assertGreater(second['options']['num_predict'], first['options']['num_predict'])
        self.assertIn('输出达到长度上限', second['messages'][1]['content'])
        for language in ('zh', 'zh-Hant', 'yue'):
            with patch.object(module, 'ollama_request', side_effect=AssertionError('中文不应翻译')):
                translated = module.translated_batch([{**row, 'text': '保留原文。'}], language, 'local', 'local')[0]
            self.assertEqual((translated['zh'], translated['en']), ('保留原文。', ''))
        with patch.object(module, 'ollama_request', return_value={'message': {'content': '{"zh":"你好。"}'}}) as request:
            translated = module.translated_batch([{**row, 'text': 'Bonjour.'}], 'fr', 'local', 'local')[0]
        self.assertEqual(request.call_args.args[2]['format']['required'], ['zh'])
        self.assertEqual((translated['text'], translated['zh'], translated['en']), ('Bonjour.', '你好。', ''))

    def test_chinese_video_needs_no_translator_even_when_gguf_is_missing(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / 'video.mp4').write_bytes(b'video')
            (directory / 'model.bin').write_bytes(b'model')
            args = SimpleNamespace(input='video.mp4', directory=temporary, prepare_only=False, portable=True,
                                   transcript_only=True, language='auto', whisper_model=temporary,
                                   device='cpu', gguf='missing.gguf')
            info = {'streams': [{'codec_type': 'video'}, {'codec_type': 'audio'}], 'format': {'duration': 2}}
            modules = {'embedded': SimpleNamespace(probe=lambda _: info),
                       'faster_whisper.audio': SimpleNamespace(decode_audio=lambda media: media.read())}
            sentence = SimpleNamespace(start=0.1, end=1, text='原文。', words=[])
            with patch.dict(sys.modules, modules), patch.object(module, 'emit') as progress, \
                    patch.object(module, 'transcribe', return_value=([sentence], SimpleNamespace(language='zh'), False)), \
                    patch.object(module, 'validate_local_model', side_effect=AssertionError('中文不应检查翻译模型')):
                module.process(args)
            self.assertNotIn('translating', [event.args[0] for event in progress.call_args_list])
            data = module.read_checkpoint(directory / 'transcript.json')
            row = data['segments'][0]
            self.assertEqual((row['text'], row['zh'], row['en']), ('原文。', '原文。', ''))
            self.assertEqual((directory / 'bilingual.srt').read_text().count('原文。'), 1)

    def test_original_timeline_precedes_model_loading_and_sentence_updates(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            rows = [{'id': i, 'text': t, 'start': i, 'end': i + 1, 'words': [{'text': t, 'start': i, 'end': i + 1}]}
                    for i, t in enumerate(['今日は。', '明日は。'])]
            events = []
            def emit(stage, _progress, _detail, **data):
                if stage == 'extracted':
                    original = module.read_checkpoint(directory / 'subtitle-progress.json')
                    self.assertEqual([row['text'] for row in original['segments']], [r['text'] for r in rows])
                    self.assertTrue(all(row['words'] and not row['zh'] for row in original['segments']))
                    events.append('original')
                if 'translation' in data:
                    update = data['translation']
                    self.assertEqual(set(update), {'id', 'zh', 'translationStatus', 'translationError'})
                    events.append(update['zh'])
            def chat(body):
                self.assertEqual(list(body['format']['properties']), ['zh'])
                events.append('chat')
                word = '今天。' if '今日は。' in body['messages'][1]['content'] else '明天。'
                return {'message': {'content': json.dumps({'zh': word})}}
            args = SimpleNamespace(transcript_only=True, translation_model='local:test', ollama_url=chat)
            with patch.object(module, 'emit', side_effect=emit), \
                    patch.object(module, 'validate_local_model', side_effect=lambda *_: events.append('validate')):
                output = module.translate_rows(rows, 'ja', args, directory)
            self.assertEqual(events, ['original', 'validate', 'chat', '今天。', 'chat', '明天。'])
            self.assertEqual(output[1]['words'], rows[1]['words'])
            module.write_subtitles(output, directory, 'ja')
            self.assertIn('今日は。\n今天。', (directory / 'bilingual.srt').read_text())
            with patch.object(module, 'emit'), patch.object(module, 'translated_batch') as translate:
                module.translate_rows(rows, 'ja', args, directory, retry=True)
                translate.assert_not_called()

    def test_translation_publishes_each_sentence_skips_failure_and_retries_only_selected(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            rows = [{'id': index, 'start': index * 2, 'end': index * 2 + 1, 'text': text, 'words': []}
                    for index, text in enumerate(['First.', 'Second.', 'Third.', 'Fourth.'])]
            args = SimpleNamespace(ollama_url=lambda _: None, translation_model='qwen:local', segment_id=None)
            snapshots = []
            def translate(batch, *_):
                saved = json.loads((directory / 'subtitle-progress.json').read_text())
                snapshots.append(saved)
                row = batch[0]
                if row['id'] in (1, 3):
                    raise ValueError('不完整的回复')
                return [{**row, 'zh': '译文 ' + str(row['id']), 'en': row['text']}]
            with patch.object(module, 'translated_batch', side_effect=translate), patch.object(module, 'emit') as emit:
                result = module.translate_rows(rows, 'en', args, directory, {'source': 1})
            self.assertEqual([row['translationStatus'] for row in result], ['translated', 'error', 'translated', 'error'])
            self.assertEqual(snapshots[0]['segments'][1]['text'], 'Second.')
            self.assertEqual(snapshots[0]['segments'][1]['en'], 'Second.')
            self.assertEqual(snapshots[0]['segments'][1]['zh'], '')
            self.assertEqual(snapshots[1]['segments'][0]['zh'], '译文 0')
            self.assertEqual(snapshots[2]['segments'][1]['translationStatus'], 'error')
            self.assertEqual(emit.call_args.kwargs['counts'], {'total': 4, 'translated': 2, 'failed': 2})
            module.write_subtitles(result, directory)
            self.assertNotIn('Second.', (directory / 'zh.srt').read_text())
            self.assertIn('Second.', (directory / 'en.srt').read_text())
            self.assertIn('Third.', (directory / 'bilingual.srt').read_text())
            args.segment_id = 1
            with patch.object(module, 'translated_batch', side_effect=lambda batch, *_: [{**batch[0], 'zh': '第二句。', 'en': batch[0]['text']}]) as translate, patch.object(module, 'emit'):
                retried = module.translate_rows(rows, 'en', args, directory, {'source': 1}, retry=True)
            self.assertEqual([call.args[0][0]['id'] for call in translate.call_args_list], [1])
            self.assertEqual(retried[0], result[0])
            self.assertEqual(retried[1]['zh'], '第二句。')
            self.assertEqual(retried[3]['translationStatus'], 'error')
            with patch.object(module, 'translated_batch', side_effect=lambda batch, *_: [{**batch[0], 'zh': '新译文', 'en': batch[0]['text']}]) as translate, patch.object(module, 'emit'):
                module.translate_rows(rows, 'en', args, directory, {'source': 2})
            self.assertEqual(translate.call_count, 4)

    def test_desktop_batches_checkpoints_but_reports_each_sentence_and_retries_errors(self):
        with tempfile.TemporaryDirectory() as temporary:
            rows = [{'id': i, 'text': str(i), 'start': i, 'end': i + 1} for i in range(65)]
            args = SimpleNamespace(transcript_only=True, translation_model='local:test', ollama_url=lambda _: None)
            def translate(batch, *_):
                row = batch[0]
                if row['id'] == 8:
                    raise ValueError('模拟失败')
                return [{**row, 'zh': '译文'}]
            with patch.object(module, 'write_json', wraps=module.write_json) as save, \
                    patch.object(module, 'emit') as progress, patch.object(module, 'translated_batch', side_effect=translate):
                result = module.translate_rows(rows, 'en', args, temporary)
                self.assertEqual(save.call_count, 4)  # Original, two batches of 32, then the last sentence.
                self.assertEqual(progress.call_count, 131)
                updates = [event.kwargs['translation'] for event in progress.call_args_list if 'translation' in event.kwargs]
                self.assertEqual([update['id'] for update in updates], list(range(65)))
                self.assertEqual(updates[8]['translationStatus'], 'error')
                self.assertEqual(progress.call_args.kwargs['counts'], {'total': 65, 'translated': 64, 'failed': 1})
            saved = module.read_checkpoint(Path(temporary) / 'subtitle-progress.json')
            self.assertEqual(saved['segments'], result)
            args.segment_id = 8
            with patch.object(module, 'emit') as progress, \
                    patch.object(module, 'translated_batch', return_value=[{**result[8], 'zh': '补译'}]) as translate:
                module.translate_rows(rows, 'en', args, temporary, retry=True)
                translate.assert_called_once()
                self.assertEqual(progress.call_args.kwargs['counts'], {'total': 65, 'translated': 65, 'failed': 0})
            saved = module.read_checkpoint(Path(temporary) / 'subtitle-progress.json')
            self.assertEqual(saved['segments'][8]['zh'], '补译')

    def test_retry_reuses_original_transcript_without_whisper_and_invalidates_changed_audio(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'source.mp4'
            source.write_bytes(b'existing video')
            args = SimpleNamespace(directory=str(directory), input=source.name, retry_translations=True, segment_id=None,
                                   ffmpeg='ffmpeg', ffprobe='ffprobe', prepare_only=False, no_subtitle_mux=True,
                                   ollama_url='local', translation_model='qwen:local')
            selection = {'selected': 0, 'channel': 'all'}
            rows = [{'id': 0, 'start': 0, 'end': 1, 'text': 'Hello.', 'words': [{'text': 'Hello.', 'start': 0.1, 'end': 0.9}],
                     'en': 'Hello.', 'zh': '', 'translationStatus': 'error', 'translationError': 'failed'}]
            module.write_json(directory / 'subtitle-progress.json', {**module.transcript_data(rows, 'en'), 'sourceKey': module.source_signature(source, selection)})
            info = {'streams': [{'codec_type': 'video'}, {'codec_type': 'audio', 'channels': 2}], 'format': {'duration': 2}}
            with patch.object(module, 'probe_video', return_value=info), patch.object(module, 'validate_local_model'), patch.object(module, 'finish_subtitles'), patch.object(module, 'emit'), \
                    patch.object(module, 'translated_batch', return_value=[{**rows[0], 'zh': '你好。'}]) as translate:
                module.process(args)
                transcript = json.loads((directory / 'transcript.json').read_text())
                self.assertEqual(transcript['segments'][0]['words'], rows[0]['words'])
                self.assertEqual(transcript['segments'][0]['zh'], '你好。')
                self.assertEqual(transcript['segments'][0]['translationStatus'], 'translated')
                self.assertFalse((directory / 'audio.wav').exists())
                args.audio_options = json.dumps({'keep': [0], 'selected': 0, 'channel': 'right'})
                with self.assertRaisesRegex(ValueError, '视频或音轨已变更'):
                    module.process(args)
                translate.assert_called_once()

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_partial_export_omits_missing_translations_and_can_finish_without_any_translation(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'preview.mp4'
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=160x90:d=1',
                            '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-y', str(source)], check=True)
            for en, expected in [('Hello.', ['eng', 'mul']), ('', [])]:
                module.write_subtitles([{'start': 0.1, 'end': 0.9, 'text': 'original', 'zh': '', 'en': en,
                                         'translationStatus': 'error'}], directory)
                module.mux_subtitles(directory, 'ffmpeg')
                info = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-of', 'json', str(directory / 'subtitled.mp4')]))
                self.assertEqual([stream['tags']['language'] for stream in info['streams'] if stream['codec_type'] == 'subtitle'], expected)
                self.assertEqual((directory / 'zh.srt').read_text(), '')

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_import_silent_video_needs_no_models_or_local_translation_service(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=160x90:d=1',
                            '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-y', str(directory / 'source.mp4')], check=True)
            args = SimpleNamespace(directory=str(directory), input='source.mp4', prepare_only=True,
                                   ffmpeg='ffmpeg', ffprobe='ffprobe', whisper_model='', translation_model='')
            with patch.object(module, 'validate_local_model') as check_model:
                module.process(args)
                check_model.assert_not_called()
            playback = json.loads((directory / 'playback.json').read_text())
            self.assertEqual(playback, {'file': 'source', 'contentType': 'video/mp4', 'mode': 'direct'})
            self.assertFalse((directory / 'preview.mp4').exists())
            info = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-of', 'json', str(directory / 'source.mp4')]))
            self.assertEqual([stream['codec_name'] for stream in info['streams']], ['h264'])
            self.assertFalse((directory / 'audio.wav').exists())
            self.assertFalse((directory / 'bilingual.vtt').exists())

    def test_common_mp4_and_webm_reuse_source_without_encoding_or_duplicate_file(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            for extension, codec, formats, mime in [('mp4', 'h264', 'mov,mp4,m4a,3gp,3g2,mj2', 'video/mp4'),
                                                    ('webm', 'vp9', 'matroska,webm', 'video/webm')]:
                source = directory / f'source.{extension}'
                source.write_bytes(b'existing video')
                info = {'streams': [{'codec_type': 'video', 'codec_name': codec, 'pix_fmt': 'yuv420p'}],
                        'format': {'format_name': formats, 'duration': 10800}}
                with patch.object(module, 'run_media') as run, patch.object(module, 'WEBM_DIRECT', True):
                    playback = module.prepare_video(source, directory, 'ffmpeg', info=info)
                    run.assert_not_called()
                self.assertEqual(playback['contentType'], mime)
                self.assertEqual(playback['mode'], 'direct')
                self.assertEqual(source.read_bytes(), b'existing video')
                self.assertFalse((directory / 'preview.mp4').exists())
                with patch.object(module, 'run_media') as run:
                    module.finish_subtitles(source, directory, SimpleNamespace(no_subtitle_mux=True), None)
                    run.assert_not_called()

    def test_hardware_fallback_keeps_original_and_commits_output_only_on_success(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'source.mov'
            source.write_bytes(b'original')
            (directory / 'preview.mp4').write_bytes(b'old preview')
            info = {'streams': [{'codec_type': 'video', 'codec_name': 'mpeg4'}], 'format': {'duration': 10800}}
            commands = []
            def render(command, progress):
                commands.append(command)
                self.assertEqual((directory / 'preview.mp4').read_bytes(), b'old preview')
                if 'h264_videotoolbox' in command:
                    Path(command[-1]).write_bytes(b'partial hardware output')
                    raise ValueError('hardware unavailable')
                progress(5400)
                Path(command[-1]).write_bytes(b'new preview')
            with patch.object(module.sys, 'platform', 'darwin'), patch.object(module, 'run_media', side_effect=render), patch.object(module, 'emit') as emit:
                playback = module.prepare_video(source, directory, 'ffmpeg', info=info)
            self.assertEqual(len(commands), 2)
            self.assertIn('libx264', commands[1])
            self.assertTrue(any(20 < call.args[1] < 95 for call in emit.call_args_list))
            self.assertEqual(playback['mode'], 'transcode')
            self.assertEqual((directory / 'preview.mp4').read_bytes(), b'new preview')
            self.assertEqual(source.read_bytes(), b'original')
            saved = (directory / 'playback.json').read_bytes()
            with patch.object(module, 'run_media', side_effect=ValueError('conversion failed')):
                with self.assertRaises(ValueError):
                    module.prepare_video(source, directory, 'ffmpeg', info=info)
            self.assertEqual((directory / 'preview.mp4').read_bytes(), b'new preview')
            self.assertEqual((directory / 'playback.json').read_bytes(), saved)
            self.assertFalse(list(directory.glob('.playback-*')))

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_real_mkv_remux_preserves_video_packets_and_reports_progress(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'source.mkv'
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=160x90:d=2',
                            '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-y', str(source)], check=True)
            with patch.object(module, 'emit') as emit:
                playback = module.prepare_video(source, directory, 'ffmpeg')
            self.assertEqual(playback['mode'], 'remux')
            self.assertTrue(any(call.args[1] > 20 for call in emit.call_args_list))
            def packets(file):
                data = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_packets',
                    '-show_entries', 'packet=data_hash', '-show_data_hash', 'sha256', '-of', 'json', str(file)]))
                return [packet['data_hash'] for packet in data['packets']]
            self.assertEqual(packets(source), packets(directory / 'preview.mp4'))

    def test_webm_is_converted_where_the_webview_cannot_play_it(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'source.webm'
            source.write_bytes(b'webm')
            info = {'streams': [{'codec_type': 'video', 'codec_name': 'vp9', 'pix_fmt': 'yuv420p'}],
                    'format': {'format_name': 'matroska,webm', 'duration': 10}}
            def render(command, progress):
                Path(command[-1]).write_bytes(b'mp4')
            with patch.object(module, 'WEBM_DIRECT', False), patch.object(module, 'run_media', side_effect=render) as run, patch.object(module, 'emit'):
                playback = module.prepare_video(source, directory, 'ffmpeg', info=info)
            run.assert_called()
            self.assertEqual(playback['file'], 'preview.mp4')
            self.assertEqual(playback['contentType'], 'video/mp4')

    def test_multichannel_audio_is_downmixed_to_stereo_while_stereo_is_copied(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'source.mkv'
            source.write_bytes(b'original')
            for channels, downmixed in [(6, True), (2, False)]:
                info = {'streams': [{'codec_type': 'video', 'codec_name': 'h264', 'pix_fmt': 'yuv420p'},
                                    {'codec_type': 'audio', 'codec_name': 'aac', 'channels': channels}],
                        'format': {'format_name': 'matroska,webm', 'duration': 10}}
                commands = []
                def render(command, progress):
                    commands.append(command)
                    Path(command[-1]).write_bytes(b'mp4')
                with patch.object(module, 'run_media', side_effect=render), patch.object(module, 'emit'):
                    module.prepare_video(source, directory, 'ffmpeg', info=info)
                command = commands[0]
                self.assertEqual(command[command.index('-c:v') + 1], 'copy')
                self.assertEqual(command[command.index('-c:a') + 1], 'aac' if downmixed else 'copy')
                self.assertEqual('-ac' in command, downmixed)
                if downmixed:
                    self.assertEqual(command[command.index('-ac') + 1], '2')

    def test_audio_track_offsets_are_relative_to_the_container(self):
        tracks = module.video_audio_tracks({'format': {'start_time': '12'}, 'streams': [
            {'codec_type': 'audio', 'start_time': '22.5'}, {'codec_type': 'audio', 'start_time': 'N/A'}]})
        self.assertEqual(tracks[0]['startSeconds'], 10.5)
        self.assertNotIn('startSeconds', tracks[1])

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_mp4_multichannel_repair_preserves_video_and_the_centre_channel(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / '原片.mp4'
            target = directory / 'preview.mp4'
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=s=160x90:d=1',
                            '-f', 'lavfi', '-i', 'anoisesrc=d=1:seed=42:amplitude=0.1', '-af', 'pan=5.1|FC=c0',
                            '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-c:a', 'aac', str(source)], check=True)
            args = SimpleNamespace(input=str(source), directory=temporary, ffmpeg='ffmpeg', ffprobe='ffprobe',
                                   repair_audio=True, force_transcode=False, audio_track=0)
            with patch.object(module, 'emit'):
                module.compatible_playback(args)
            self.assertEqual(json.loads((directory / 'playback.json').read_text())['mode'], 'audio')
            def video_hash(path):
                return subprocess.check_output(['ffmpeg', '-v', 'error', '-i', str(path), '-map', '0:v:0',
                                                '-c:v', 'copy', '-f', 'hash', '-'])
            self.assertEqual(video_hash(source), video_hash(target))
            audio = next(s for s in module.probe_video(target, 'ffprobe')['streams'] if s['codec_type'] == 'audio')
            self.assertEqual((audio['codec_name'], audio['channels']), ('aac', 2))
            pcm = subprocess.check_output(['ffmpeg', '-v', 'error', '-i', str(target), '-vn', '-f', 's16le', '-'])
            for offset in (1, 3):
                self.assertTrue(any(1 < value < 254 for value in pcm[offset::4]))

    def test_audio_repair_reencodes_stereo_aac_and_falls_back_if_video_copy_fails(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            info = {'streams': [{'codec_type': 'video', 'codec_name': 'h264', 'pix_fmt': 'yuv420p'},
                                {'codec_type': 'audio', 'codec_name': 'aac', 'channels': 2}],
                    'format': {'format_name': 'mp4', 'duration': 1}}
            commands = []
            def render(command, progress):
                commands.append(command)
                if len(commands) == 1:
                    raise ValueError('copy failed')
                Path(command[-1]).write_bytes(b'mp4')
            with patch.object(module, 'run_media', side_effect=render), patch.object(module, 'emit'), \
                    patch.object(module, 'HARDWARE_ENCODERS', {}):
                module.prepare_video(directory / 'source.mp4', directory, 'ffmpeg', info=info, repair_audio=True)
            self.assertEqual([cmd[cmd.index('-c:v') + 1] for cmd in commands], ['copy', 'libx264'])
            self.assertEqual([cmd[cmd.index('-c:a') + 1] for cmd in commands], ['aac', 'aac'])

    def test_desktop_playback_fallback_never_returns_the_failed_source(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            for extension, codec, force, copy in [('webm', 'vp9', False, False), ('mp4', 'h264', False, True),
                                                   ('mov', 'h264', False, True), ('m4v', 'h264', False, True),
                                                   ('mp4', 'h264', True, False),
                                                   ('mkv', 'h264', False, True), ('mkv', 'h264', True, False)]:
                with self.subTest(extension=extension, force=force):
                    source = directory / f'测试 片源.{extension}'
                    source.write_bytes(b'original')
                    output = directory / f'{extension}-{force}'
                    output.mkdir()
                    args = SimpleNamespace(input=str(source), directory=str(output), portable=True,
                                           ffmpeg='bundled-ffmpeg', force_transcode=force)
                    def probe(path, *, playback):
                        self.assertTrue(playback)
                        self.assertEqual(path, source)
                        return {'streams': [{'codec_type': 'video', 'codec_name': codec, 'pix_fmt': 'yuv420p'},
                                            {'codec_type': 'audio', 'codec_name': 'opus'}],
                                'format': {'format_name': extension, 'duration': 10}}
                    def render(command, progress):
                        self.assertEqual(command[0], 'bundled-ffmpeg')
                        self.assertIn('file,pipe', command)
                        self.assertEqual(command[command.index('-c:v') + 1], 'copy' if copy else 'libx264')
                        self.assertIn('aac', command)
                        Path(command[-1]).write_bytes(b'mp4')
                    with patch.dict(sys.modules, {'embedded': SimpleNamespace(probe=probe)}), \
                            patch.object(module, 'WEBM_DIRECT', True), patch.object(module, 'HARDWARE_ENCODERS', {}), \
                            patch.object(module, 'run_media', side_effect=render), patch.object(module, 'emit') as emit:
                        module.compatible_playback(args)
                    self.assertEqual(emit.call_args.args[:2], ('complete', 100))
                    self.assertEqual(source.read_bytes(), b'original')
                    self.assertEqual((output / 'preview.mp4').read_bytes(), b'mp4')

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_library_conversion_verifies_full_duration_and_preserves_all_audio_tracks(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / '多语言.mkv'
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=s=160x90:d=2',
                            '-f', 'lavfi', '-i', 'anullsrc=r=44100:cl=mono:d=2',
                            '-f', 'lavfi', '-i', 'anullsrc=r=48000:cl=stereo:d=2',
                            '-map', '0:v', '-map', '1:a', '-map', '2:a', '-metadata:s:a:0', 'language=eng',
                            '-metadata:s:a:1', 'language=jpn', '-c:v', 'mpeg4', '-c:a', 'pcm_s16le', str(source)], check=True)
            args = SimpleNamespace(input=str(source), directory=temporary, ffmpeg='ffmpeg', ffprobe='ffprobe',
                                   library_video=True, force_transcode=False, audio_track=0)
            with patch.object(module, 'emit'):
                module.compatible_playback(args)
            target = directory / 'preview.mp4'
            self.assertEqual(json.loads((directory / 'verified.json').read_text())['size'], target.stat().st_size)
            streams = module.probe_video(target, 'ffprobe')['streams']
            self.assertEqual([s['codec_name'] for s in streams], ['h264', 'aac', 'aac'])
            self.assertEqual([s['tags']['language'] for s in streams[1:]], ['eng', 'jpn'])

    def test_missing_audio_prevents_library_replacement(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / 'clip.mkv'
            source.write_bytes(b'input')
            args = SimpleNamespace(input=str(source), directory=temporary, ffmpeg='ffmpeg', ffprobe='ffprobe',
                                   library_video=True, force_transcode=False, audio_track=0)
            video = {'codec_type': 'video', 'codec_name': 'h264'}
            for output in [[video], [video, {'codec_type':'audio'}]]:
                info = [{'streams': [video, {'codec_type':'audio'}], 'format': {'duration': 30}},
                        {'streams': output, 'format': {'duration': 30 if len(output) == 1 else 5}}]
                with patch.object(module, 'emit'), patch.object(module, 'probe_video', side_effect=info), \
                        patch.object(module, 'prepare_video'), self.assertRaises(ValueError):
                    module.compatible_playback(args)
                self.assertFalse((source.parent / 'verified.json').exists())
                self.assertEqual(source.read_bytes(), b'input')

    def test_desktop_playback_rejects_missing_video_track(self):
        with tempfile.TemporaryDirectory() as temporary:
            source = Path(temporary) / 'audio.webm'
            source.write_bytes(b'audio')
            args = SimpleNamespace(input=str(source), portable=False, ffprobe='ffprobe')
            info = {'streams': [{'codec_type': 'audio'}]}
            with patch.object(module, 'probe_video', return_value=info), patch.object(module, 'emit'), \
                    self.assertRaisesRegex(ValueError, '视频轨道'):
                module.compatible_playback(args)

    def test_windows_tries_media_foundation_before_libx264(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'source.mov'
            source.write_bytes(b'original')
            info = {'streams': [{'codec_type': 'video', 'codec_name': 'mpeg4'}], 'format': {'duration': 10}}
            commands = []
            def render(command, progress):
                commands.append(command)
                if 'h264_mf' in command:
                    raise ValueError('no media foundation encoder')
                Path(command[-1]).write_bytes(b'new preview')
            with patch.object(module.sys, 'platform', 'win32'), patch.object(module, 'run_media', side_effect=render), patch.object(module, 'emit'):
                module.prepare_video(source, directory, 'ffmpeg', info=info)
            self.assertIn('h264_mf', commands[0])
            self.assertIn('libx264', commands[1])

    def test_vision_ocr_prefers_bundled_helper(self):
        with tempfile.TemporaryDirectory() as temporary:
            helper = Path(temporary) / 'vision-ocr'
            helper.write_bytes(b'')
            args = SimpleNamespace(ocr_helper=str(helper))
            with patch.object(module.sys, 'platform', 'darwin'):
                self.assertEqual(module.vision_command(args, 0.5), [str(helper), '0.5', '1'])
            with patch.object(module.sys, 'platform', 'win32'):
                self.assertIsNone(module.vision_command(args, 0.5))

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_real_webm_import_and_text_only_subtitles_keep_original_container(self):
        module.WEBM_DIRECT = True
        self.addCleanup(setattr, module, 'WEBM_DIRECT', module.sys.platform == 'win32')
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            source = directory / 'source.webm'
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=160x90:d=1',
                '-c:v', 'libvpx-vp9', '-deadline', 'realtime', '-cpu-used', '8', '-pix_fmt', 'yuv420p', '-y', str(source)], check=True)
            original = source.read_bytes()
            args = SimpleNamespace(directory=str(directory), input='source.webm', prepare_only=True,
                                   ffmpeg='ffmpeg', ffprobe='ffprobe', no_subtitle_mux=True)
            module.process(args)
            self.assertEqual(module.existing_playback(directory), {'file': 'source', 'contentType': 'video/webm', 'mode': 'direct'})
            with patch.object(module, 'run_media') as run:
                module.finish_subtitles(source, directory, args, None)
                run.assert_not_called()
            self.assertEqual(source.read_bytes(), original)
            self.assertFalse((directory / 'preview.mp4').exists())

    @unittest.skipUnless(shutil.which('ffmpeg') and shutil.which('ffprobe'), 'FFmpeg is not installed')
    def test_export_has_switchable_subtitles_and_unchanged_video_packets(self):
        with tempfile.TemporaryDirectory() as directory:
            directory = Path(directory)
            # A silent visual test fixture; no speech, sound, music, or model inference is generated.
            subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'lavfi', '-i', 'color=c=black:s=160x90:d=2',
                            '-c:v', 'libx264', '-pix_fmt', 'yuv420p', '-y', str(directory / 'preview.mp4')], check=True)
            module.write_subtitles([{'start': 0.1, 'end': 1.8, 'zh': '中文字幕', 'en': 'English subtitle'}], directory)
            module.mux_subtitles(directory, 'ffmpeg')
            info = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-show_streams', '-of', 'json', str(directory / 'subtitled.mp4')]))
            tracks = [stream for stream in info['streams'] if stream['codec_type'] == 'subtitle']
            self.assertEqual(len(tracks), 3)
            self.assertEqual([track['codec_name'] for track in tracks], ['mov_text'] * 3)
            self.assertEqual([track['tags']['language'] for track in tracks], ['zho', 'eng', 'mul'])
            self.assertEqual([track['disposition']['default'] for track in tracks], [0, 0, 1])
            def packets(file):
                value = json.loads(subprocess.check_output(['ffprobe', '-v', 'error', '-select_streams', 'v:0', '-show_packets',
                                                           '-show_entries', 'packet=data_hash', '-show_data_hash', 'sha256', '-of', 'json', str(file)]))
                return [packet['data_hash'] for packet in value['packets']]
            self.assertEqual(packets(directory / 'preview.mp4'), packets(directory / 'subtitled.mp4'))
            extracted = subprocess.check_output(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(directory / 'subtitled.mp4'),
                                                 '-map', '0:s:2', '-f', 'srt', '-']).decode('utf-8')
            self.assertIn('中文字幕\nEnglish subtitle', extracted.replace('\r\n', '\n'))


if __name__ == '__main__':
    result = unittest.main(exit=False).result
    if not result.wasSuccessful():
        raise SystemExit(1)
    print('subtitle pipeline checks passed')

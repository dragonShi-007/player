import base64
from io import BytesIO
from pathlib import Path
import sys
import unittest
import wave
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import external_ai
import pipeline


class ExternalTests(unittest.TestCase):
    def test_bailian_sentence_and_speaker_timestamps(self):
        item = {'begin_time':120, 'end_time':1350, 'text':'你好！', 'sentence_end':True,
                'words':[{'text':'你好','begin_time':135,'end_time':1120,'punctuation':'！'}]}
        row, = external_ai.timeline({'output':{'sentence':item}}, 2, 'auto')
        self.assertEqual((row.start, row.end, row.words[0].start, row.language), (.12,1.35,.135,'zh'))
        second = dict(item, text='Hello!', speaker_id=1, begin_time=1400, end_time=1800, words=[])
        rows = list(external_ai.timeline({'output':{'sentences':[item,second],'sentence':second}}, 2, 'mixed'))
        self.assertEqual(len(rows),2)
        self.assertEqual(rows[-1].speaker,1)
        with self.assertRaises(ValueError):
            list(external_ai.timeline({'output':{'text':'no timestamps'}}, 4, 'auto'))

    def test_openai_word_timeline(self):
        words = [{'start':0,'end':.3,'word':'First'},{'start':.5,'end':.8,'word':'Second'}]
        rows = [{'start':0,'end':.4,'text':'First'},{'start':.5,'end':1,'text':'Second'}]
        result = list(external_ai.timeline({'segments':rows,'words':words,'language':'english'},1,'auto'))
        self.assertEqual([s.words[0].word for s in result],['First','Second'])
        self.assertEqual(result[0].language,'en')

    def test_chunk_offsets_and_resumed_audio(self):
        import numpy as np
        from types import SimpleNamespace
        import tempfile
        samples = np.full(36 * 16000, .2, dtype=np.float32)
        def call(op, language, audio):
            with wave.open(BytesIO(base64.b64decode(audio))) as wav:
                self.assertEqual((wav.getnchannels(),wav.getframerate(),wav.getsampwidth()),(1,16000,2))
                self.assertLessEqual(wav.getnframes(),28*16000)
            return {'output':{'sentence':{'text':'Test','begin_time':100,'end_time':1000}}}
        with tempfile.TemporaryDirectory() as d, patch.object(external_ai,'exchange',side_effect=call), patch.object(pipeline,'emit'):
            args = SimpleNamespace(external_speech='test',language='auto',speech_journal=Path(d)/'journal',speech_key={'id':1})
            first, language,_ = pipeline.recognize(samples,args,None,None,False,10,36,True)
            self.assertEqual(language,'mixed')
            self.assertEqual(len(first),2)
            self.assertGreater(first[1]['start'],20)
            second,_,_ = pipeline.recognize(samples,args,None,None,False,10,36,True)
            self.assertEqual(second[:2],first)
            self.assertAlmostEqual(second[2]['start'],first[-1]['end']+.1)

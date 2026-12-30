import unittest
import sys
from pathlib import Path
from types import SimpleNamespace as Obj
from unittest.mock import patch

sys.path.insert(0,str(Path(__file__).resolve().parents[2]/'worker'))
import recognition as r


class Refinement(unittest.TestCase):
    def test_split_and_align_without_dropping_unmatched_text(self):
        words = [Obj(word='hello',start=.5,end=1.9),Obj(word='world',start=3,end=4)]
        s = Obj(text='hello world',words=words,start=0,end=5,avg_logprob=-1)
        uncertain = []
        lines = list(r.refine([s],False,uncertain))
        self.assertEqual([l.text for l in lines],['hello','world'])
        self.assertEqual(len(uncertain),2)
        self.assertAlmostEqual(lines[0].start,.44)
        self.assertEqual(len(list(r.timed_sentences(s,False))),1)
        s.text = 'hello mysterious world'
        self.assertEqual(list(r.timed_sentences(s)),[s])

    def test_review_only_low_confidence_matching_language(self):
        rows = [{'start':1.,'end':3.,'text':'bad'}, {'start':4.,'end':6.,'text':'keep'}]
        best = Obj(text='good',avg_logprob=-.1,no_speech_prob=0,compression_ratio=1,
                   words=[Obj(word='good',start=0,end=1)])
        calls = []
        def load(name,**kwargs):
            calls.append(name)
            return Obj(supported_languages=['en'],transcribe=lambda *a,**kw:([best],None))
        with patch.dict(sys.modules,{'faster_whisper':Obj(WhisperModel=load)}):
            out = r.review_rows(rows,[(1,3,-1)],'en','en','specialist','default',False,
                                '',0,'',1,lambda i:None,lambda args:b'',lambda s:[])
            self.assertEqual([x['text'] for x in out],['good','keep'])
            self.assertEqual(calls,['specialist'])

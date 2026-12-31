from pathlib import Path
import json
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
import study


class StudyTests(unittest.TestCase):
    def respond(self, request, response):
        with patch.object(study, 'LocalChat') as factory:
            chat = factory.return_value
            chat.return_value = {'message': {'content': json.dumps(response)}}
            result = study.study(request, 'test-model', lambda *_: None)
            chat.close.assert_called_once()
            return result, chat

    def test_summary_rejects_fabricated_chapter_ids(self):
        result, _ = self.respond({'mode': 'outline', 'lines': ['字幕']*200},
                                 {'summary': '介绍', 'keywords': ['词'],
                                  'chapters': [{'id': 199, 'title': '结尾'}, {'id': 888, 'title': '错'},
                                               {'id': 0, 'title': '开头'}, {'id': True, 'title': '错'}]})
        self.assertEqual([r['id'] for r in result['chapters']], [0, 199])
        self.assertTrue(result['sampled'])

    def test_sentence_context_is_bounded(self):
        result, chat = self.respond({'mode': 'sentence', 'lines': ['Z'+str(i) for i in range(10)], 'index': 5},
                                    {'meaning': '说明'})
        message = chat.call_args.args[0]['messages'][0]['content']
        self.assertIn('Z3', message)
        self.assertNotIn('Z8', message)
        self.assertEqual(result['meaning'], '说明')

    def test_review_preserves_original_and_rejects_invalid_rewrites(self):
        source = ['他今夭回家', 'hello world']
        result, _ = self.respond({'mode': 'correct', 'lines': source},
                                 {'changes': [{'id': 0, 'text': '他今天回家'}, {'id': 0, 'text': '他今夭到家'},
                                              {'id': 1, 'text': '中文'}, {'id': 9, 'text': '错误'}]})
        self.assertEqual(result['changes'], [{'id': 0, 'text': '他今天回家'}])
        self.assertEqual(source[0], '他今夭回家')

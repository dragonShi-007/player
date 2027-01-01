from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'worker'))
from dialogue import dialogue_text


class DialogueTest(unittest.TestCase):
    def test_sounds_without_speech(self):
        for text in (
            '…', '♪ ♫', '♪ sung words ♪', '[music playing] (applause)', '[GASPS]', '*Sighs*',
            '(breathing heavily)', '[woman screaming]', '（叹气声）', '【笑い声】', '［한숨］',
            'Ahhh!!', 'ＡＡＡＨＨＨ…', 'Aah! Aah!', 'Ugh...', 'Haaa!', 'Mmmm…', 'Ha ha ha!',
            'ああっ！', 'あーーーっ', 'はぁはぁ…', 'ウゥッ', 'んっ', '으아악!', '啊啊啊！', 'ха-ха-ха',
        ):
            with self.subTest(text=text):
                self.assertEqual(dialogue_text(text), '')

    def test_no_length_duration_or_generic_repetition_cutoff(self):
        for text in (
            'A', 'I', '9', '007', 'Hi!', 'Oh no!', 'Go!', 'Go! Go!', 'No! No!', 'Help!',
            'Huh?', 'Uh-huh', 'Uh-uh', 'Mm-hmm', 'Scream!', 'Stop laughing!', 'Ana!',
            'Oui', '¿Sí?', 'はい', 'え？', 'ええ', 'うえ', 'うん', 'あっ、待って！', '네', '好', '不', '救命',
            '(I know.)', '【待って】', '[Alex]', '[uncertain annotation]', 'Ahhhh ' + 'a' * 5900 + 'b',
        ):
            with self.subTest(text=text[:80]):
                self.assertEqual(dialogue_text(text), text)

    def test_only_explicit_sound_directions_are_stripped_from_mixed_lines(self):
        for text, dialogue in (
            ('[sighs] Please wait!', 'Please wait!'),
            ('(laughing) Hi, [Alice]!', 'Hi, [Alice]!'),
            ('【ため息】大丈夫？', '大丈夫？'),
            ('（叹气）Help!', 'Help!'),
            ('Go [door slams] now!', 'Go now!'),
            ('♪ song ♪ Are you there?', 'Are you there?'),
            ('Ah, yes. (gasps)', 'Ah, yes.'),
        ):
            with self.subTest(text=text):
                self.assertEqual(dialogue_text(text), dialogue)

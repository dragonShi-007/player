"""Conservative, local filtering of video subtitle text before translation."""
import re
import unicodedata


# Only remove known directions inside delimiters. Parentheses can also
# contain spoken asides, names or an entire second speaker's dialogue.
_DIRECTION = re.compile(
    r'\[[^\[\]]{1,96}\]|\([^()]{1,96}\)|【[^【】]{1,96}】|（[^（）]{1,96}）|'
    r'［[^［］]{1,96}］|\*[^*]{1,96}\*')
_SOUND_LABEL = re.compile(
    r'(?:(?:man|woman|boy|girl|people|crowd|audience|both|all) )?'
    r'(?:(?:sigh|gasp|groan|moan|scream|shriek|yell|shout|laugh|grunt|'
    r'cough|pant|yawn|whimper|cheer)(?:s|ing)?|(?:chuckl|giggl|sneez|wheez|whistl)(?:es?|ing)'
    r'|(?:heavy |rapid |deep )?breathing(?: heavily| hard)?|breathes heavily|crying|sobs?|sobbing|clapping|laughter)'
    r'|applause|silence|inaudible|indistinct chatter|footsteps|door (?:slams?|opens|closes)'
    r'|(?:background |dramatic |soft |upbeat )?music(?: playing| continues| fades)?'
    r'|叹气|嘆氣|叹息|嘆息|喘息|喘气|喘氣|呻吟|尖叫|笑|大笑|哭|呼吸|咳嗽|音乐|音樂|掌声|掌聲|背景音乐'
    r'|ため息|溜息|悲鳴|笑い|叫び|喘ぎ|泣き|拍手|音楽|息切れ|bgm'
    r'|한숨|웃음|비명|신음|박수|음악|숨소리|soupirs?|rires?|suspiros?|risas?|gritos?')

# Match *every* token, never just a prefix or a short duration. Keep real
# words, including repeated ones, numbers, and replies like "uh-huh".
_VOCALIZATION = re.compile(
    r'a{3,}|o{3,}|u{3,}|(?:[aou]+h+)+|u+g+h+|a+r+g+h*|h+m+|m{3,}|ha{2,}h*|hu{2,}h*'
    r'|(?:ha){2,}h*|(?:he){2,}|(?:hi){3,}'
    r'|[あぁアァ][あぁアァーっッ]+|[うぅウゥ][うぅウゥーっッ]+|[おぉオォ][おぉオォーっッ]+'
    r'|(?:[はハ][ぁァあアー]+[っッ]*)+|[んン][んンっッー]+'
    r'|[啊呀喔哦噢唉哎呃哈哼呜嗚呵咳]+|[아으어오하흐앗악]{2,}|[ㅋㅎ]{2,}|[аоу]{3,}|[аоу]+х+')


def _strip_direction(match):
    label = unicodedata.normalize('NFKC', match[0][1:-1]).casefold()
    label = ' '.join(label.split()).strip(' .!…')
    if _SOUND_LABEL.fullmatch(label) or (label.endswith(('声', '聲')) and _SOUND_LABEL.fullmatch(label[:-1])):
        return ' '
    return match[0]


def dialogue_text(text):
    """Return only the model input, or an empty string for a non-dialogue cue."""
    cleaned = _DIRECTION.sub(_strip_direction, text)
    cleaned = re.sub(r'[♪♫][^♪♫\n]*[♪♫]', ' ', cleaned)
    if cleaned != text:
        cleaned = ' '.join(cleaned.split())
    tokens = re.findall(r'[^\W_]+', unicodedata.normalize('NFKC', cleaned).casefold())
    if tokens == ['uh', 'uh'] or (len(tokens) == 2 and re.fullmatch(r'm+ hm+', ' '.join(tokens))):
        return cleaned
    if not tokens or all(_VOCALIZATION.fullmatch(token) for token in tokens):
        return ''
    if len(tokens) >= 2 and all(token in ('ha', 'heh', 'ха') for token in tokens):
        return ''
    return cleaned

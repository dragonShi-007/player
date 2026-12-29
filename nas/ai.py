"""Local Whisper directories and installed loopback Ollama models only."""
import json
import re


def routes(config, models):
    settings = json.loads((config / 'ai.json').read_text(encoding='utf8'))
    if not isinstance(settings, dict) or set(settings) != {'video', 'music'}:
        raise ValueError('只支持本地模型，请按 ai.example.json 更新 /config/ai.json')
    result = {}
    for kind, pair in settings.items():
        if not isinstance(pair, dict) or set(pair) != {'speech', 'translation'}:
            raise ValueError('每项仅可设置 speech 和 translation')
        speech, translation = pair['speech'], pair['translation']
        if not isinstance(speech, str) or not re.fullmatch(r'[\w-][\w.-]{0,199}', speech):
            raise ValueError('speech 应为 /models 下的单个 Whisper 目录名')
        if translation is not None and (
            not isinstance(translation, str) or 'cloud' in translation.lower()
            or not re.fullmatch(r'[a-zA-Z0-9][a-zA-Z0-9._-]*(?::[a-zA-Z0-9._-]+)?', translation)
        ):
            raise ValueError('translation 仅支持本机已安装的 Ollama 模型名或 null')
        path = models / speech
        if path.is_symlink():
            raise ValueError('模型目录不允许使用符号链接')
        result[kind] = (path, translation)
    return result

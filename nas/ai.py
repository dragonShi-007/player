"""NAS administrator configuration. Only route labels are sent to the browser."""
import base64
import json
import re
from urllib.parse import urlsplit

import aiohttp


class ProviderError(Exception):
    """A public error with no provider body or credentials."""


def routes(config, models):
    settings = json.loads((config / 'ai.json').read_text(encoding='utf8'))

    def profile(name, speech):
        if not name and not speech:
            return None
        entry = settings['models'][name]
        provider = entry['provider']
        model = entry['model'].strip()
        if not model or not re.fullmatch(r'[\w.:-]+', name):
            raise ValueError('请检查模型名称')
        if provider == 'whisper' and speech:
            if not re.fullmatch(r'[\w-][\w.-]*', model):
                raise ValueError('Whisper 模型必须是 /models 下的目录名')
            return dict(label=f'本地 Whisper · {model}', path=models / model)
        url = entry['url'].rstrip('/')
        parsed = urlsplit(url)
        if (not parsed.hostname or parsed.username is not None or parsed.query or parsed.fragment
                or parsed.scheme not in ('http', 'https')):
            raise ValueError('请检查模型服务地址')
        key = entry.get('keyFile')
        if provider not in ('bailian', 'openai', 'ollama') or (provider == 'ollama' and speech):
            raise ValueError('模型类型与用途不匹配')
        if (key or provider == 'bailian') and parsed.scheme != 'https':
            raise ValueError('带密钥的服务及百炼必须使用 HTTPS')
        if key and not re.fullmatch(r'[\w-]+\.key', key):
            raise ValueError('密钥文件名应为 name.key')
        token = (config / key).read_text().strip() if key else ''
        if not token and (provider == 'bailian' or key):
            raise ValueError('请检查密钥文件')
        if provider == 'ollama' and 'cloud' in model.lower():
            raise ValueError('本地 Ollama 请使用离线模型')
        return dict(provider=provider, url=url, token=token, model=model,
                    label=f'{provider} · {model} → {parsed.hostname}')

    result = {}
    for kind in ('video', 'music'):
        route = settings[kind]
        result[kind] = (profile(route['speech'], True), profile(route.get('translation'), False))
    return result


async def exchange(client, profile, request):
    model = profile['model']
    provider = profile['provider']
    headers = {}
    if profile['token']:
        headers['Authorization'] = 'Bearer ' + profile['token']
    speech = request['op'] == 'speech'
    if speech and provider == 'bailian':
        headers['X-DashScope-SSE'] = 'disable'
        content = {'type': 'input_audio', 'input_audio': {'data': 'data:audio/wav;base64,' + request['audio']}}
        payload = dict(model=model, input={'messages': [{'role': 'user', 'content': [content]}]},
                       parameters={'format': 'wav', 'sample_rate': '16000'})
        body = dict(json=payload)
    elif speech:
        data = aiohttp.FormData()
        data.add_field('model', model)
        data.add_field('response_format', 'verbose_json')
        for unit in ('segment', 'word'):
            data.add_field('timestamp_granularities[]', unit)
        data.add_field('file', base64.b64decode(request['audio']), filename='clip.wav', content_type='audio/wav')
        body = dict(data=data)
    else:
        messages = [{'role': 'system', 'content': 'Translate into Simplified Chinese. Return JSON with key zh.'},
                    {'role': 'user', 'content': request['prompt']}]
        payload = dict(model=model, stream=False, messages=messages)
        if provider == 'ollama':
            payload.update(format='json', options={'temperature': 0})
        else:
            payload.update(temperature=0)
            if provider == 'bailian':
                payload.update(enable_thinking=False)
        body = dict(json=payload)

    async with client.post(profile['url'], headers=headers, allow_redirects=False, **body) as response:
        if response.status != 200:
            raise ProviderError(f'模型服务 HTTP {response.status}，请检查接口、密钥、权限和额度')
        raw = bytearray()
        async for chunk in response.content.iter_chunked(65536):
            raw.extend(chunk)
            if len(raw) > 4 * 1024 * 1024:
                raise ProviderError('模型返回内容过大')
    result = json.loads(raw)
    if speech:
        if not any(k in result for k in ('output', 'segments', 'words', 'text')):
            raise ProviderError('识别响应缺少时间轴')
        return result
    choice = result if provider == 'ollama' else result['choices'][0]
    return {'message': {'content': choice['message']['content']}, 'done_reason': choice.get('finish_reason')}

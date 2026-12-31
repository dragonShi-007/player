"""Network policy for a single native engine invocation, never the NAS server.

Only the installer may temporarily enable HTTP transport, for a manifest
download. Python audit events do not cover native codecs, which use separate
protocol allowlists in the media layer.
"""
from contextlib import contextmanager
from contextvars import ContextVar
import socket
import sys
from urllib.parse import urlsplit

_enabled = False
_sources = frozenset()
_download = ContextVar('model_download', default=None)
_FAMILIES = (
    ('huggingface.co', 'hf.co', 'hf-mirror.com'),
    ('github.com', 'githubusercontent.com'),
)


def _allows_url(url, origin):
    try:
        parsed = urlsplit(url)
        if (parsed.scheme != 'https' or not parsed.hostname or parsed.username is not None
                or parsed.password is not None or parsed.fragment or (parsed.port or 443) != (origin.port or 443)):
            return False
    except ValueError:
        return False
    host = parsed.hostname
    # Build-time custom mirrors may redirect on their own host. The public
    # distribution hosts also issue signed links to their download CDNs.
    if host == origin.hostname:
        return True
    for family in _FAMILIES:
        if origin.hostname in family and any(host == base or host.endswith('.' + base) for base in family):
            return True
    return False


def _audit(event, args):
    if event == 'urllib.Request':
        origin = _download.get()
        url, data, _, method = args
        if origin is None or method != 'GET' or data is not None or not _allows_url(url, origin):
            raise PermissionError('仅允许从受信任的 HTTPS 来源下载模型')
    elif event.startswith('socket.'):
        if event in ('socket.bind', 'socket.connect', 'socket.sendto', 'socket.sendmsg'):
            if args[0].family == socket.AF_UNIX:
                return
            if event == 'socket.connect' and _download.get() is not None:
                return
        elif event in ('socket.getaddrinfo', 'socket.gethostbyaddr', 'socket.gethostbyname',
                       'socket.getnameinfo'):
            if _download.get() is not None:
                return
        else:
            return
        raise PermissionError('本地处理禁止网络访问')


def enable(args):
    global _enabled, _sources
    if _enabled:
        raise RuntimeError('网络策略已设置')
    online = args.install in ('auto', 'china', 'official', 'vocals')
    if online and (args.input or args.study or args.lesson or args.offline_dir or args.gguf or
                    args.transcript_only or args.translate_captions or args.embedded_captions):
        raise ValueError('模型下载不能与媒体处理或离线安装共用任务')
    if online:
        from model_setup import PACK, VOCALS, sources
        if args.install == 'vocals':
            items = [VOCALS]
        elif args.install_only:
            items = [PACK[0 if args.install_only == 'whisper' else 1]]
        else:
            items = PACK
        _sources = frozenset(url for item in items for _, url in sources(item, args.install))
    _enabled = True
    sys.addaudithook(_audit)


@contextmanager
def download(url):
    if not _enabled:
        # The developer's packaging scripts also use the HTTPS reader.
        yield
        return
    origin = urlsplit(url)
    if url not in _sources or not _allows_url(url, origin) or origin.query:
        raise PermissionError('此任务不能发起模型下载')
    token = _download.set(origin)
    try:
        yield
    finally:
        _download.reset(token)

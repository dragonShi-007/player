"""One desktop speech job. Keep all access to the Metal model on one thread."""
from collections import deque
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
from pathlib import Path
import time


class TranslationSession:
    def __init__(self, args, translate, emit, playback_delay):
        self.args = args
        self.translate = translate
        self.emit = emit
        self.playback_delay = playback_delay
        self.marker = Path(args.directory) / '.playing'
        self.pool = self.chat = None
        self.pending = deque()
        self.failed = False
        self.progress = 0
        self.count = 0
        plan = args.plan
        self.enabled = (plan.get('parallelTranslation') and args.device == 'cpu'
                        and not any(plan.get(k) for k in ('cpuOnly', 'translationCpuOnly', 'mlxModel')))
        self.model_plan = dict(plan, requireMetal=True, threads=1)
        model = Path(args.gguf)
        stat = model.stat()
        self.key = hashlib.sha256(json.dumps(
            [args.speech_key, args.translation_model, str(model), stat.st_size, stat.st_mtime_ns],
            sort_keys=True).encode())
        self.journal = Path(args.directory) / 'translations.jsonl'
        self.saved = {}
        if self.journal.exists():
            self._restore()

    def _restore(self):
        # A pause may have interrupted a write, including within a UTF-8 character.
        with self.journal.open('rb+') as file:
            if file.seek(0, 2) > 96 << 20:
                file.truncate(0)
                return
            file.seek(0)
            while True:
                start = file.tell()
                line = file.readline(32768)
                if not line:
                    break
                if not line.endswith(b'\n') or len(self.saved) >= 30000:
                    file.truncate(start)
                    break
                try:
                    key, zh = json.loads(line)
                except (TypeError, ValueError):
                    continue
                if isinstance(key, str) and len(key) == 64 and isinstance(zh, str) and 0 < len(zh) <= 4000:
                    self.saved[key] = zh

    def _fingerprint(self, row, language):
        # Vocal review can replace text or retime a cue without changing its ID.
        key = self.key.copy()
        key.update(json.dumps([language, row['id'], row['start'], row['end'], row['text']]).encode())
        return key.hexdigest()

    def lookup(self, row, language):
        return self.saved.get(self._fingerprint(row, language))

    def remember(self, row, language, zh):
        key = self._fingerprint(row, language)
        with self.journal.open('a', encoding='utf8') as file:
            file.write(json.dumps([key, zh], ensure_ascii=False) + '\n')
        self.saved[key] = zh
        plan = self.args.plan
        plan.setdefault('translationMode', 'serial')
        if 'firstTranslationMs' not in plan and hasattr(self.args, 'started'):
            plan['firstTranslationMs'] = round(1000 * (time.monotonic() - self.args.started))

    def offer(self, row, language):
        if not self.enabled or self.failed:
            return
        while self.pending and self.pending[0].done():
            self.pending.popleft().result()
        # Never make Whisper wait for a slow translator. The final pass fills gaps.
        if len(self.pending) >= 32:
            return
        if self.pool is None:
            self.pool = ThreadPoolExecutor(max_workers=1, thread_name_prefix='gemma')
        self.pending.append(self.pool.submit(self._preview, row, language))

    def _preview(self, row, language):
        if self.failed:
            return
        zh = self.lookup(row, language)
        if not zh:
            try:
                if self.chat is None:
                    from embedded import LocalChat
                    self.chat = LocalChat(self.args.gguf, self.model_plan)
                zh = self.translate([row], language, self.chat, self.args.translation_model)[0]['zh']
            except Exception:
                # Defer CPU fallback until the speech model has been released.
                self.failed = True
                self.args.plan['translationMode'] = 'fallback'
                self.emit('transcribing', self.progress, '并行翻译不可用，识别完成后将继续翻译剩余句子')
                self._release()
                return
            self.args.plan.update(translationMode='parallel', translationDevice=self.model_plan.get('translationDevice'))
            self.remember(row, language, zh)
        self.count += 1
        self.emit('translation-preview', self.progress, f'正在识别 · 已翻译 {self.count} 句',
                  translation=dict(id=row['id'], zh=zh, translationStatus='translated', translationError=''))
        if self.marker.exists():
            time.sleep(self.playback_delay(self.marker, .08))

    def finish_preview(self):
        # Fence off previews before vocal review, stream reset or final snapshot.
        for future in reversed(self.pending):
            future.cancel()
        while self.pending:
            future = self.pending.popleft()
            if not future.cancelled():
                future.result()

    def __call__(self, body):
        # Reuse the same Gemma context for the remaining serial requests.
        return self.pool.submit(self.chat, body).result()

    def _release(self):
        if self.chat is not None:
            chat, self.chat = self.chat, None
            chat.close()

    def close(self):
        if self.pool is not None:
            try:
                self.finish_preview()
                self.pool.submit(self._release).result()
            finally:
                self.pool.shutdown(cancel_futures=True)

"""Minimal synthetic indexed-session fixture shared by isolated033 tests."""
import json
from pathlib import Path
from types import SimpleNamespace
import uuid


def row(text, kind='assistant', **extra):
    return {'kind': kind, 'text': text, 'timestamp': 1, **extra}


class Fixture:
    def __init__(self, folder, rows):
        self.id, self.history_version = str(uuid.uuid4()), 'v1'
        self.path = Path(folder) / (self.id + '.jsonl')
        self.path.write_text(''.join(json.dumps(value) + '\n' for value in rows), encoding='utf-8')
        self.calls, self.pause, self.resume = 0, None, None
        self.refresh()

    def refresh(self):
        stat = self.path.stat()
        self.identity, self.offset, self.mtime = (stat.st_dev, stat.st_ino), stat.st_size, stat.st_mtime
        self.offsets = []
        with self.path.open('rb') as stream:
            while True:
                position = stream.tell()
                if not stream.readline():
                    break
                self.offsets.append(position)
        self.entries_seen = len(self.offsets)

    def append(self, value):
        with self.path.open('a', encoding='utf-8') as stream:
            stream.write(json.dumps(value) + '\n')
        self.refresh()

    def history(self, before, count=64, text_limit=16 * 1024 * 1024):
        self.calls += 1
        if self.pause is not None:
            self.pause.set()
            assert self.resume.wait(5), 'fixture scan not released'
        start, result = max(0, before - count), []
        with self.path.open('rb') as stream:
            for index in range(start, before):
                stream.seek(self.offsets[index])
                value = json.loads(stream.readline())
                value['sequence'] = index + 1
                if len(value['text']) > text_limit:
                    value['text'], value['text_more'] = value['text'][:text_limit], True
                result.append(value)
        return SimpleNamespace(timeline=result), start, before

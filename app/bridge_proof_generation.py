"""Bounded synchronous fingerprint of the existing public display-proof layout.

This produces invalidation tokens only. It never verifies or assigns an author;
BridgeProvenance and verified_display_text remain the authority for that work.
"""
import hashlib
import json
import os
from pathlib import Path
import re
import stat

from chat_search_index import SearchIndexError

UUID = re.compile(r'[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}')
HEX = re.compile(r'[0-9a-f]{64}')


def _stamp(value):
    return (value.st_dev, value.st_ino, value.st_mode, value.st_size,
            value.st_mtime_ns, value.st_ctime_ns)


def _safe(path):
    for member in (path, *path.parents):
        try:
            value = member.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(value.st_mode) or getattr(value, 'st_file_attributes', 0) & 0x400:
            raise SearchIndexError('Display-proof path contains a link or reparse point')


def bridge_proof_generation(root, *, max_targets=128, max_native_dirs=4096,
                            max_files=8192, max_bytes=8 * 1024 * 1024):
    """Hash all known proof targets, including missing/new/ambiguous claims.

    The fixed three-level layout is the one used by BridgeProvenance._read.
    Unexpected entries and over-budget trees fail409; they do not yield a token
    that could be mistaken for a complete scan. No unbounded recursive walker.
    """
    if any(type(value) is not int or value < 1 for value in (max_targets, max_native_dirs, max_files, max_bytes)):
        raise ValueError('Invalid proof-generation budget')
    path = Path(os.path.abspath(root))
    _safe(path)
    hasher = hashlib.sha256()
    counts = {'targets': 0, 'native_dirs': 0, 'files': 0, 'bytes': 0}
    def emit(value):
        hasher.update(json.dumps(value, ensure_ascii=True, separators=(',', ':')).encode('ascii'))
        hasher.update(b'\n')
    emit(['bridge-proof-layout-v1', str(path)])
    try:
        root_stat = path.lstat()
    except FileNotFoundError:
        emit(['missing'])
        if path.exists():
            raise SearchIndexError('Display-proof root appeared during generation read')
        return hasher.hexdigest()

    def walk(directory, level):
        _safe(directory)
        before = directory.lstat()
        if not stat.S_ISDIR(before.st_mode):
            raise SearchIndexError('Display-proof layout expects a directory')
        emit(['directory', str(directory.relative_to(path)), _stamp(before)])
        items = []
        with os.scandir(directory) as iterator:
            for item in iterator:
                if level == 0:
                    counts['targets'] += 1
                    valid = UUID.fullmatch(item.name) and counts['targets'] <= max_targets
                elif level == 1:
                    counts['native_dirs'] += 1
                    valid = HEX.fullmatch(item.name) and counts['native_dirs'] <= max_native_dirs
                else:
                    counts['files'] += 1
                    valid = (re.fullmatch(r'[0-9a-f]{64}\.json', item.name)
                             and counts['files'] <= max_files)
                if not valid:
                    raise SearchIndexError('Display-proof layout changed or exceeded its generation budget')
                items.append(item.name)
        for name in sorted(items):
            child = directory / name
            if level < 2:
                walk(child, level + 1)
                continue
            _safe(child)
            before_file = child.lstat()
            if not stat.S_ISREG(before_file.st_mode) or not 0 < before_file.st_size <= 4096:
                raise SearchIndexError('Display-proof file has an unsupported type or size')
            counts['bytes'] += before_file.st_size
            if counts['bytes'] > max_bytes:
                raise SearchIndexError('Display-proof bytes exceed the generation budget')
            with child.open('rb') as stream:
                opened = os.fstat(stream.fileno())
                raw = stream.read(4097)
                after_open = os.fstat(stream.fileno())
            _safe(child)
            if (len(raw) != before_file.st_size or _stamp(opened) != _stamp(before_file)
                    or _stamp(after_open) != _stamp(before_file) or _stamp(child.lstat()) != _stamp(before_file)):
                raise SearchIndexError('Display-proof file changed during generation read')
            emit(['file', str(child.relative_to(path)), _stamp(before_file), hashlib.sha256(raw).hexdigest()])
        _safe(directory)
        if _stamp(directory.lstat()) != _stamp(before):
            raise SearchIndexError('Display-proof directory changed during generation read')
    try:
        walk(path, 0)
        if _stamp(path.lstat()) != _stamp(root_stat):
            raise SearchIndexError('Display-proof root changed during generation read')
    except OSError as error:
        raise SearchIndexError('Display-proof generation is temporarily unavailable') from error
    return hasher.hexdigest()

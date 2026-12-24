"""Local Codex/Cockpit monitor. Python 3.11+, standard library only."""

import argparse
from array import array
import base64
import sys
import copy
import codecs
from collections import deque, OrderedDict
from contextlib import closing, contextmanager
from datetime import datetime, timedelta
import hashlib
import gzip
import ipaddress
import hmac
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import math
import os
from pathlib import Path
import re
import secrets
import select
import sqlite3
import struct
import sys
import tempfile
import threading
import time
from functools import lru_cache
import uuid
from urllib.parse import parse_qs, urlsplit


ROOT = Path(getattr(sys, "_MEIPASS", Path(__file__).resolve().parent))
sys.dont_write_bytecode = True
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))
from preview import activity_meta, fast_parse, output_meta, tool_presentation
from chat_search import search_conversation
from chat_search_index import VisibleSearchIndex, SearchIndexError
from bridge_proof_generation import bridge_proof_generation
from search_queries import LatestSearchRequests
from bridge_provenance import BridgeProvenance, verified_display_text
from quota_usage import QuotaUsage
from control import Controller, ControlAuth, ControlError, identifier
from notifications import WindowsNotifier
from push_alerts import PushAlerts
from notification_preferences import NotificationPreferences
from updates import UpdateChecker, client_update_status
from android_updates import AndroidUpdates, AndroidUpdateUnavailable, APK_NAME, DOWNLOAD_PATH
from agent_threads import AgentThreads
from account_activity import summarize_speeds, visible_speed, RECENT_SECONDS
from watchdog import Watchdog
from watchdog_adapter import DesktopWatchdogAdapter
from subagent_recovery import SubagentRecovery
from pet import PetManager
from pet_actions import PetActions
from pet_notifications import ActivityLedger
from turn_outcome import terminal_outcome
from provider_notices import is_account_switch_notice
from terminal_records import terminal_header, project_terminal
from user_image_records import user_image_header, read_user_image_record
from fork_history import ForkHistory, ForkHistoryError
from external_control import ExternalControl
from desktop_questions import REPLY_START, desktop_question, visible_question_reply, question_replies
from desktop_messages import (extract_incoming, extract_worker_event, extract_agent_message,
                              extract_outgoing_desktop, native_send_call, extract_outgoing_agent,
                              NativeAgentLinks, COLLABORATOR_FIELDS)
from automation_messages import automation_message
from thread_timers import ThreadTimers
from attachments import Attachments
from permission_hook import PermissionHook, TRANSPORT as HOOK_TRANSPORT
from human_input import HumanInput, TRANSPORT as HUMAN_TRANSPORT
from app_paths import migrate_app_data
from notification_control import NotificationControl
from chat_controls import ChatControls
DATA_FOLDER = migrate_app_data()
SESSION_ROOT = Path.home() / ".codex" / "sessions"
FORK_HISTORY = ForkHistory(SESSION_ROOT.parent, DATA_FOLDER / "fork-history")
LOCK_ROOT = Path.home() / ".codex" / "thread-writer-locks"
LOG_DB = Path.home() / ".cockpit_tools" / "codex_local_access_logs.sqlite"
MAX_TEXT = 4000
MAX_ENTRIES = 300
MAX_LINE = 2 * 1024 * 1024
MAX_CALL_IMAGE_RECORD = 64 * 1024 * 1024
MAX_CALL_IMAGE_BYTES = 20 * 1024 * 1024
CHAT_IMAGE_MIME = {'image/png', 'image/jpeg', 'image/webp', 'image/gif'}
WINDOWS = {"1h", "today", "24h", "2d"}
HEALTH_PROBE_PROMPT = 'Reply with the single word OK.'
CHAT_WORKSPACE_PATTERN = re.compile(r'/Documents/Codex/\d{4}-\d{2}-\d{2}/[^/]+$', re.IGNORECASE)


def workspace_label(cwd):
    path = cwd.replace('\\', '/').rstrip('/')
    if CHAT_WORKSPACE_PATTERN.search(path):
        return 'Thư mục chat'
    return path.rsplit('/', 1)[-1]


@lru_cache(maxsize=32)
def verified_probe_directory(cwd):
    """Only the known scratchpad retry helpers establish a probe origin."""
    normalized = str(cwd).replace('\\', '/').rstrip('/')
    if not re.search(r'/temp/claude/[a-f0-9]+/[a-f0-9-]+/scratchpad/codex$', normalized, re.I):
        return False
    for name in ('run-job.sh', 'resume-job.sh', 'wait-resume.sh'):
        try:
            file = Path(cwd) / name
            if file.is_symlink() or file.stat().st_size > 65536:
                continue
            for line in file.read_text(encoding='utf-8').splitlines():
                if ('until echo "' + HEALTH_PROBE_PROMPT + '"' in line
                        and 'codex exec' in line and '-s read-only' in line):
                    return True
        except (OSError, UnicodeError):
            pass
    return False
# Only a loopback reverse proxy may use explicitly configured tailnet hostnames.
REMOTE_PROXY_HOSTS = set()
for remote_config in [ROOT / 'remote-access.json', DATA_FOLDER / 'remote-access.json']:
    try:
        remote_settings = json.loads(remote_config.read_text(encoding='utf-8'))
        REMOTE_PROXY_HOSTS.update(host.lower() for host in remote_settings.get('allowed_proxy_hosts', [])
                                 if isinstance(host, str) and re.fullmatch(r'[a-z0-9][a-z0-9.-]{1,240}\.ts\.net(?::[0-9]{1,5})?', host.lower()))
    except (OSError, ValueError, TypeError, AttributeError):
        pass
ID_PATTERN = re.compile(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$")
SECRET = re.compile(
    r"(?i)(bearer\s+)[A-Za-z0-9._~+/=-]{12,}"
    r"|\bsk-[A-Za-z0-9_-]{16,}"
    r'|((?:access_token|refresh_token|id_token|api_key|authorization)[\s\"\x27:=]+)[^\s,}\"\x27]{8,}'
)


def safe_text(value, limit=MAX_TEXT):
    if not isinstance(value, str):
        if value is None:
            return ""
        value = json.dumps(value, ensure_ascii=False, separators=(",", ":"))
    value = value[:limit + 100]
    lower = value.lower()
    if any(marker in lower for marker in ("bearer", "sk-", "access_token", "refresh_token", "id_token", "api_key", "authorization")):
        value = SECRET.sub(lambda m: (m.group(1) or m.group(2) or "") + "[đã ẩn]", value)
    return value[:limit] + ("…" if len(value) > limit else "")


def stamp(value, fallback=0):
    try:
        return datetime.fromisoformat(str(value).replace("Z", "+00:00")).timestamp()
    except (ValueError, TypeError, OverflowError):
        return fallback


def numeric(value):
    try:
        result = float(value or 0)
        return max(0, result) if math.isfinite(result) else 0
    except (ValueError, TypeError, OverflowError):
        return 0


def cutoff(window, now):
    if window == "today":
        return datetime.fromtimestamp(now).replace(hour=0, minute=0, second=0, microsecond=0).timestamp()
    if window == "2d":
        return (datetime.fromtimestamp(now).replace(hour=0, minute=0, second=0, microsecond=0)
                - timedelta(days=1)).timestamp()
    return now - (3600 if window == "1h" else 86400)


def content_text(parts, limit=MAX_TEXT + 100):
    if not isinstance(parts, list):
        return ""
    return "\n".join(p["text"][:limit] for p in parts
                     if isinstance(p, dict) and isinstance(p.get("text"), str))[:limit]


def message_images(parts, max_images=None):
    """Read every admitted embedded image; source record bytes bound memory.

    Optional explicit limits are for callers requesting a preview, never the
    authoritative user-message count or image ordinal inventory.
    """
    if not isinstance(parts, list):
        return []
    images = []
    for part in parts:
        if not isinstance(part, dict) or part.get('type') != 'input_image':
            continue
        url = part.get('image_url')
        if not isinstance(url, str) or not url.startswith('data:image/'):
            continue
        prefix, separator, value = url.partition(',')
        if separator and prefix.endswith(';base64') and prefix[5:-7] in CHAT_IMAGE_MIME and value:
            images.append((prefix[5:-7], value))
            if max_images is not None and len(images) == max_images:
                break
    return images


def valid_image_signature(mime, data):
    return ((mime == 'image/png' and data.startswith(b'\x89PNG\r\n\x1a\n'))
            or (mime == 'image/jpeg' and data.startswith(b'\xff\xd8\xff'))
            or (mime == 'image/gif' and data.startswith((b'GIF89a', b'GIF87a')))
            or (mime == 'image/webp' and data.startswith(b'RIFF') and data[8:12] == b'WEBP'))


def real_user(text):
    text = re.sub(r"\A\s*<(codex_internal_context|external_goal_objective)\b[^>]*>.*?(?:</\1>|\Z)",
                  "", text, flags=re.S | re.I).strip()
    text = re.sub(r"<(environment_context|permissions instructions|collaboration_mode)>.*?</\1>",
                  "", text, flags=re.S | re.I).strip()
    if not text or text.startswith(("# AGENTS.md", "<INSTRUCTIONS>", "<system", "<developer")):
        return ""
    return text


_MEMORY_FOOTER = re.compile(r"(?:^|\n)[ \t]*<oai-mem-citation>\s*<citation_entries>[\s\S]*?"
                            r"</citation_entries>(?:\s*<rollout_ids>[\s\S]*?</rollout_ids>)?"
                            r"\s*</oai-mem-citation>\s*\Z")
_ANNOTATION = re.compile(r':codex-annotation\{index="\d+"(?: id="[\w-]+")?\}[ \t]*')
_COMPACTION_HEADER = re.compile(rb'^\s*\{\s*"timestamp"\s*:\s*"[^"]{1,40}"\s*,'
                                rb'\s*(?:"ordinal"\s*:\s*\d+\s*,)?\s*"type"\s*:\s*"compacted"\s*,')
_COMPACTION_RESPONSE_ID = re.compile(rb'"compaction_response_id"\s*:\s*"([\w-]{1,160})"')


def assistant_text(text):
    if re.fullmatch(r"\s*::browser-complete\{[^\r\n]*\}\s*", text):
        return ""
    return _ANNOTATION.sub("", _MEMORY_FOOTER.sub("", text)).rstrip()


def normalize_tool_output(value, strip_headers=True, _depth=0):
    """Turn the JS exec tool's Python-repr/JSON output into readable text."""
    if _depth >= 8:
        return clean_tool_headers(str(value))
    if isinstance(value, (list, dict)):
        parsed = value
    else:
        text = value if isinstance(value, str) else json.dumps(value, ensure_ascii=False)
        parsed = None
        if len(text) <= MAX_LINE:
            parsed = fast_parse(text)
        if parsed is None:
            parsed = ("Kết quả vượt giới hạn đọc an toàn." if len(text) > MAX_LINE
                      and text.lstrip().startswith(("[", "{")) else text)
    if isinstance(parsed, list):
        pieces = []
        for part in parsed:
            if isinstance(part, dict) and isinstance(part.get("text"), str):
                pieces.append(normalize_tool_output(part["text"], strip_headers, _depth + 1))
            elif isinstance(part, str):
                pieces.append(normalize_tool_output(part, strip_headers, _depth + 1))
        text = "\n".join(pieces) if pieces else ""
    elif isinstance(parsed, dict):
        if "output" in parsed:
            output = parsed["output"]
            text = normalize_tool_output(output, strip_headers, _depth + 1) if output else "(không có output)"
        elif isinstance(parsed.get("text"), str):
            text = normalize_tool_output(parsed["text"], strip_headers, _depth + 1)
        elif isinstance(parsed.get("content"), list):
            text = normalize_tool_output(parsed["content"], strip_headers, _depth + 1)
        elif "chunk_id" in parsed and set(parsed) <= {"chunk_id", "exit_code", "session_id", "wall_time_seconds"}:
            text = "(không có output)"
        else:
            text = json.dumps(parsed, ensure_ascii=False)
    else:
        text = str(parsed)
        if isinstance(parsed, str) and parsed != value and parsed.lstrip().startswith(("{", "[")):
            return normalize_tool_output(parsed, strip_headers, _depth + 1)
    if not strip_headers:
        return text
    cleaned = clean_tool_headers(text)
    if cleaned != text and cleaned.lstrip().startswith(("{", "[")):
        return normalize_tool_output(cleaned, True, _depth + 1)
    return cleaned


_NOISE_LINE = re.compile(r"^[ \t]*(?:Warning: truncated output \(original token count: \d+\)|Total output lines: \d+)[ \t]*\r?(?:\n|$)", re.M)
_HEADER_LINE = re.compile(r"(?:Script completed|Output:|Wall time:?\s*[\d.]+\s*(?:s|seconds?))\s*")


def clean_tool_headers(text):
    # Only the displayed part matters (MAX_TEXT); headers sit at the top.
    text = text[:MAX_TEXT * 4]
    if "Warning: truncated" in text or "Total output lines" in text:
        text = _NOISE_LINE.sub("", text)
    lines = text.splitlines()
    begin = 0
    while begin < len(lines):
        line = lines[begin].strip()
        if line and not _HEADER_LINE.fullmatch(line):
            break
        begin += 1
    return "\n".join(lines[begin:]) if begin else text


def oversized_tool_output_header(prefix):
    """Project only a canonical, validated JSON header before its output value.

    Never search body text for IDs or parse/decode image data. Reordered fields,
    unknown keys, duplicate keys and a header beyond 16 KiB fail closed.
    """
    try:
        source = codecs.getincrementaldecoder('utf-8')('strict').decode(prefix[:16384], final=False)
        decoder = json.JSONDecoder()
        position = 0
        def whitespace():
            nonlocal position
            while position < len(source) and source[position] in ' \t\r\n': position += 1
        def token(expected):
            nonlocal position
            whitespace()
            if not source.startswith(expected, position): raise ValueError('Unexpected header token')
            position += len(expected)
        def value():
            nonlocal position
            whitespace(); result, position = decoder.raw_decode(source, position); return result
        root, payload = {}, {}
        token('{')
        while True:
            key = value(); token(':')
            if key == 'payload':
                if root.get('type') != 'response_item' or not isinstance(root.get('timestamp'), str): return None
                token('{')
                while True:
                    child = value(); token(':')
                    if child == 'output':
                        whitespace()
                        if (payload.get('type') not in {'function_call_output', 'custom_tool_call_output'}
                                or not isinstance(payload.get('call_id'), str) or not 1 <= len(payload['call_id']) <= 160
                                or position >= len(source) or source[position] not in '[{\"'):
                            return None
                        return {'timestamp': root['timestamp'], 'type': 'response_item',
                                '_output_offset': len(source[:position].encode('utf-8')),
                                'payload': {'type': payload['type'], 'call_id': payload['call_id'],
                                            'output': '(Kết quả quá lớn; nội dung đã được bỏ qua an toàn.)'}}
                    if child not in {'type', 'id', 'call_id'} or child in payload: return None
                    payload[child] = value()
                    if not isinstance(payload[child], str): return None
                    token(',')
            if key not in {'timestamp', 'ordinal', 'type'} or key in root: return None
            root[key] = value()
            if key == 'ordinal' and type(root[key]) is not int: return None
            if key != 'ordinal' and not isinstance(root[key], str): return None
            token(',')
    except (ValueError, TypeError, UnicodeError, RecursionError, IndexError):
        return None


def validate_oversized_tool_output(stream, begin, end, header):
    """Validate an opaque JSON value and canonical metadata trailer in chunks.

    No string value/key is stored or interpreted. The original output bytes are
    never decoded as base64; metadata after output is forbidden, including a
    second call_id. Only the known Desktop passthrough/root metadata objects
    may follow output. Malformed/overdeep values fail closed.
    """
    position = stream.tell()
    try:
        stream.seek(begin + header['_output_offset'])
        remaining = end - begin - header['_output_offset']
        stack = []
        mode, escape, unicode_left, atom = '', False, 0, ''
        root_started, root_done, trailer = False, False, ''
        decoder = codecs.getincrementaldecoder('utf-8')('strict')
        def completed():
            nonlocal root_done
            if stack:
                stack[-1][1] = 'comma'
            else:
                root_done = True
        while remaining:
            chunk = stream.read(min(65536, remaining))
            if not chunk: return False
            remaining -= len(chunk)
            text = decoder.decode(chunk, final=remaining == 0)
            for char in text:
                reprocess = True
                while reprocess:
                    reprocess = False
                    if root_done:
                        trailer += char
                        if len(trailer) > 16384: return False
                        continue
                    if mode == 'string':
                        if unicode_left:
                            if char not in '0123456789abcdefABCDEF': return False
                            unicode_left -= 1; continue
                        if escape:
                            escape = False
                            if char == 'u': unicode_left = 4
                            elif char not in '"\\/bfnrt': return False
                            continue
                        if char == '\\': escape = True
                        elif char == '"':
                            mode = ''
                            if stack and stack[-1][1] == 'key_string': stack[-1][1] = 'colon'
                            else: completed()
                        elif ord(char) < 32: return False
                        continue
                    if mode == 'atom':
                        if char in ',]} \t\r\n':
                            if atom not in ('true', 'false', 'null') and not re.fullmatch(r'-?(?:0|[1-9][0-9]*)(?:\.[0-9]+)?(?:[eE][+-]?[0-9]+)?', atom): return False
                            mode, atom = '', ''; completed(); reprocess = True; continue
                        atom += char
                        if len(atom) > 128: return False
                        continue
                    if char in ' \t\r\n': continue
                    state = stack[-1][1] if stack else 'value'
                    kind = stack[-1][0] if stack else None
                    if state in ('key', 'first_key'):
                        if char == '}' and state == 'first_key': stack.pop(); completed()
                        elif char == '"': stack[-1][1] = 'key_string'; mode = 'string'
                        else: return False
                    elif state == 'colon':
                        if char != ':': return False
                        stack[-1][1] = 'value'
                    elif state == 'comma':
                        if char == ',': stack[-1][1] = 'key' if kind == 'object' else 'value'
                        elif char == ('}' if kind == 'object' else ']'): stack.pop(); completed()
                        else: return False
                    elif state in ('value', 'first_value'):
                        if char == ']' and state == 'first_value': stack.pop(); completed(); continue
                        if not stack:
                            if root_started: return False
                            root_started = True
                        if char == '{': stack.append(['object', 'first_key'])
                        elif char == '[': stack.append(['array', 'first_value'])
                        elif char == '"': mode = 'string'
                        elif char in '-0123456789tfn': mode, atom = 'atom', char
                        else: return False
                        if len(stack) > 64: return False
                    else: return False
        if not (root_started and root_done and not stack and not mode): return False
        def unique(pairs):
            result = {}
            for key, value in pairs:
                if key in result: raise ValueError('Duplicate terminal trailer key')
                result[key] = value
            return result
        tail = json.loads('{"payload":{"output":null' + trailer, object_pairs_hook=unique,
                          parse_constant=lambda value: (_ for _ in ()).throw(ValueError('Non-JSON constant')))
        return (set(tail) <= {'payload', 'metadata'} and isinstance(tail.get('payload'), dict)
                and set(tail['payload']) <= {'output', 'internal_chat_message_metadata_passthrough'}
                and all(isinstance(value, dict) for key, value in tail.items() if key == 'metadata')
                and all(isinstance(value, dict) for key, value in tail['payload'].items()
                        if key == 'internal_chat_message_metadata_passthrough'))
    except (OSError, ValueError, TypeError, UnicodeError, KeyError, RecursionError):
        return False
    finally:
        stream.seek(position)


def desktop_question_replay_header(prefix):
    """Classify canonical native metadata without parsing tool/message bodies.

    'question' requires a questions array before parsing the complete record.
    None means the bounded header cannot establish a safe classification.
    The caller then rejects the replay instead of retaining possibly stale UI.
    """
    try:
        source = codecs.getincrementaldecoder('utf-8')('strict').decode(prefix[:16384], final=False)
        decoder, position = json.JSONDecoder(), 0
        def token(expected):
            nonlocal position
            while position < len(source) and source[position] in ' \t\r\n':
                position += 1
            if not source.startswith(expected, position):
                raise ValueError('Incomplete question replay header')
            position += len(expected)
        def scalar():
            nonlocal position
            token('')
            if position >= len(source) or source[position] in '{[':
                raise ValueError('Not scalar header metadata')
            value, position = decoder.raw_decode(source, position)
            if isinstance(value, str) and '\0' in value:
                raise ValueError('Invalid metadata string')
            return value
        def fields():
            token('{')
            seen = set()
            while True:
                key = scalar()
                if not isinstance(key, str) or key in seen:
                    raise ValueError('Invalid metadata key')
                seen.add(key)
                token(':')
                yield key
                token(',')
        kind = None
        for key in fields():
            if key == 'payload':
                break
            if key not in {'timestamp', 'ordinal', 'type'}:
                return None
            value = scalar()
            if key == 'type':
                kind = value
                if kind not in {'event_msg', 'response_item'}:
                    return False
        if kind is None:
            return None
        subtype = None
        for key in fields():
            if key == 'type':
                subtype = scalar()
                if kind == 'event_msg':
                    if subtype in {'task_started', 'turn_aborted', 'task_aborted', 'shutdown_complete', 'user_message'}:
                        return True
                    if subtype != 'item_completed':
                        return False
                elif subtype != 'message':
                    return False
            elif kind == 'response_item' and key == 'role':
                return scalar() == 'user' if subtype == 'message' else None
            elif kind == 'event_msg' and key == 'item':
                if subtype != 'item_completed':
                    return None
                for child in fields():
                    if child == 'type':
                        return 'question' if scalar() == 'AgentMessage' else False
                    if child not in {'id', 'phase'}:
                        return None
                    scalar()
            elif key in {'id', 'thread_id', 'turn_id', 'timestamp', 'phase', 'status'}:
                scalar()
            else:
                return None
    except (ValueError, TypeError, UnicodeError, RecursionError):
        return None


class Session:
    def __init__(self, path, stat, text_limit=MAX_TEXT):
        self.text_limit = text_limit
        self.path = path
        self.history_sources = FORK_HISTORY.source_ranges(path)
        self.identity = (stat.st_dev, stat.st_ino)
        self.offset = 0
        self.mtime = stat.st_mtime
        self.id = path.stem[-36:]
        self.title = ""
        self.cwd = ""
        self.originator = ""
        self.source = ""
        self.agent_name = ""
        self.parent_id = ""
        self.agent_path = ""
        self.thread_source = ""
        self.model = ""
        self.start = 0
        self.last_event = 0
        self.last_assistant = ""
        self.turn_start = 0
        self.has_final_message = False
        self.pending_final = None
        self.async_questions = {}
        self.completion = None
        self.completions = []
        self.revoked_completions = []
        self.active_turns = set()
        self.unkeyed_active = False
        self.completed = False
        self.turn_status = None
        self.turn_error = None
        self.current_turn_id = None
        self.timeline = deque(maxlen=MAX_ENTRIES)
        self.conversation_tail = ()
        self.user_messages = []
        self.automation_input_id = None
        self.entry_offsets = array('Q')
        self.line_offset = None
        self.tool_count = 0
        self.history_version = str(time.time_ns())
        self.feed_cache = None
        self.feed_status = None
        self.preview_cache = None
        self.entries_seen = 0
        self.skipped = 0
        self.duplicates = {}
        self.collaborator_seen = {}
        self.native_send_calls = {}
        self.native_send_links = {}
        self.caught_up = False
        self.waiting_for_record_end = False
        self.partial_record_fingerprint = None

    def entry(self, kind, text, ts, **extra):
        # A provider switch item can be observed once through the live event
        # stream and again when the same native record is reconciled from the
        # indexed history.  Its native message id is authoritative; do not
        # render the same notice twice.  Keep this bounded to the retained
        # timeline so a recycled id from an unrelated old turn is harmless.
        if kind == 'provider_notice' and extra.get('message_id'):
            message_id = extra['message_id']
            if any(entry.get('kind') == kind and entry.get('message_id') == message_id
                   for entry in self.timeline):
                return
        if kind in {'user', 'assistant', 'collaborator'}:
            visible = safe_text(text, MAX_LINE)
            if len(visible) > self.text_limit:
                extra['text_more'] = True
            text = visible[:self.text_limit] + ('…' if len(visible) > self.text_limit else '')
        else:
            text = safe_text(text, MAX_LINE if kind in {"tool_call", "tool_output"} else MAX_TEXT)
        if not text and kind not in {"tool_output", "reasoning"} and not extra.get('image_count') and not extra.get('automation'):
            return
        if kind in {"user", "assistant"}:
            prev = self.duplicates.get(kind)
            duplicate_text = (extra.get('text_digest', text) if kind == 'user'
                              else extra.get('automation', {}).get('source_digest', text))
            signature = hashlib.sha256(duplicate_text.encode("utf-8")).digest()
            self.duplicates[kind] = (signature, ts)
            if prev and prev[0] == signature and abs(ts - prev[1]) < 5:
                previous = self.user_messages[-1] if kind == 'user' and self.user_messages else None
                distinct = previous and extra.get('message_id') and previous.get('message_id') and extra['message_id'] != previous['message_id']
                if not distinct:
                    if previous and extra:
                        sequence = previous['sequence']
                        if extra.get('message_id') and self.line_offset is not None and sequence <= len(self.entry_offsets):
                            # Prefer the original message record for image reads;
                            # the preceding user_message event has no image data.
                            self.entry_offsets = array('Q', self.entry_offsets)
                            self.entry_offsets[sequence - 1] = self.line_offset
                        def enrich(entry):
                            if entry.get('sequence') != sequence:
                                return entry
                            return {**entry, **extra, 'image_count': max(entry.get('image_count', 0), extra.get('image_count', 0))}
                        self.timeline = deque((enrich(e) for e in self.timeline), maxlen=MAX_ENTRIES)
                        self.user_messages = [enrich(e) for e in self.user_messages]
                        self.conversation_tail = tuple(enrich(e) for e in self.conversation_tail)
                    return
        self.entries_seen += 1
        if self.line_offset is not None:
            self.entry_offsets.append(self.line_offset)
        if kind == "tool_call":
            self.tool_count += 1
        self.timeline.append({"kind": kind, "text": text, "timestamp": ts,
                              "sequence": self.entries_seen, **extra})
        if kind in {'user', 'assistant', 'collaborator'}:
            self.conversation_tail = (*self.conversation_tail[-1:], dict(self.timeline[-1]))
        if kind == 'user':
            self.user_messages = [*self.user_messages[-79:], dict(self.timeline[-1])]

    def consume(self, item):
        if not isinstance(item, dict):
            return
        if item.get("type") == "compacted":
            ts = stamp(item.get("timestamp"), self.last_event or self.mtime)
            self.last_event = max(self.last_event, ts)
            self.entry("compacted", "Codex đã nén ngữ cảnh", ts)
            return
        p = item.get("payload")
        if not isinstance(p, dict):
            return
        ts = stamp(item.get("timestamp"), self.last_event or self.mtime)
        self.last_event = max(self.last_event, ts)
        kind = item.get("type")
        source_owner = next((owner for start, end, owner in self.history_sources
                             if self.line_offset is not None and start <= self.line_offset < end), self.id)
        inherited = source_owner != self.id
        incoming = (extract_incoming(item) or extract_worker_event(item, source_owner)
                    or extract_agent_message(item) or extract_outgoing_desktop(item, source_owner))
        if incoming:
            self.collaborator_entry(incoming, source_owner, ts)
            return
        if not inherited and is_desktop_session(self) and not is_subagent_session(self):
            self.observe_desktop_questions(kind, p)
        if kind == "session_meta":
            # Forked/subagent rollouts also contain inherited parent session_meta.
            # The file's owner remains authoritative throughout its full history.
            if p.get('id') != self.id:
                return
            self.cwd = safe_text(p.get("cwd"), 1000)
            self.originator = safe_text(p.get("originator"), 100)
            source = p.get("source")
            self.source = source if isinstance(source, str) else "subagent" if isinstance(source, dict) and isinstance(source.get("subagent"), dict) else ""
            subagent = source.get('subagent') if isinstance(source, dict) else None
            spawn = subagent.get('thread_spawn', {}) if isinstance(subagent, dict) else {}
            if not isinstance(spawn, dict):
                spawn = {}
            self.agent_name = safe_text(p.get('agent_nickname') or spawn.get('agent_nickname'), 100)
            self.parent_id = safe_text(spawn.get('parent_thread_id') or p.get('forked_from_id'), 100)
            self.agent_path = safe_text(p.get('agent_path') or spawn.get('agent_path'), 400)
            self.thread_source = safe_text(p.get('thread_source'), 100)
            self.start = stamp(p.get("timestamp"), ts)
        elif kind == "turn_context":
            self.cwd = safe_text(p.get("cwd") or self.cwd, 1000)
            self.model = safe_text(p.get("model") or self.model, 150)
        elif kind == "event_msg":
            event = p.get("type")
            turn = p.get("turn_id")
            if event == "task_started":
                self.completed = False
                self.completion = None
                self.turn_status = 'running'
                self.turn_error = None
                self.current_turn_id = turn if isinstance(turn, str) else None
                self.turn_start = ts
                self.has_final_message = False
                self.duplicates.clear()
                if isinstance(turn, str):
                    # A thread runs one turn at a time. An interrupted/restarted
                    # older turn may never have written its terminal record.
                    self.active_turns = {turn}
                    self.unkeyed_active = False
                else:
                    self.active_turns.clear()
                    self.unkeyed_active = True
            elif event in {"task_complete", "task_failed", "turn_failed", "turn_aborted", "task_aborted", "shutdown_complete"}:
                if isinstance(turn, str) and self.current_turn_id and turn != self.current_turn_id:
                    # A delayed old completion must not end the newer turn.
                    return
                needs_fallback = not self.has_final_message
                outcome, error = terminal_outcome(p, event)
                if self.turn_status in {'failed', 'blocked', 'cancelled'} and outcome == 'completed':
                    return  # A duplicate success cannot erase this turn's failure.
                self.turn_status = outcome
                self.turn_error = {**error, 'turn_id': turn, 'at': ts} if error else None
                self.completed = self.turn_status == 'completed'
                if not self.completed:
                    self.completion = None
                    self.completions = [row for row in self.completions if row['turn_id'] != turn]
                    if isinstance(turn, str) and not inherited:
                        self.revoked_completions = [*[
                            row for row in self.revoked_completions if row['turn_id'] != turn
                        ][-31:], {'turn_id': turn, 'at': ts, 'status': self.turn_status}]
                # A failed turn never inherits an earlier successful answer.
                completion_body = self.last_assistant if self.has_final_message else ''
                self.has_final_message = False
                self.active_turns.clear()
                self.unkeyed_active = False
                if self.turn_error:
                    self.entry('error', self.turn_error['message'], ts,
                               code=self.turn_error['code'], turn_id=turn)
                if self.turn_status == 'cancelled':
                    self.entry("aborted", "Đã huỷ lượt", ts)
                message = p.get("last_agent_message")
                if needs_fallback and self.completed:
                    self.message("assistant", message, ts)
                    completion_body = self.last_assistant if isinstance(message, str) and message else ''
                if self.completed and not inherited:
                    self.completion = {'turn_id': turn or str(ts), 'at': ts, 'status': 'completed'}
                    event = {**self.completion, 'body': completion_body}
                    self.completions = [*[
                        row for row in self.completions if row['turn_id'] != event['turn_id']
                    ][-15:], event]
            elif event in {"user_message", "agent_message"}:
                self.message("user" if event == "user_message" else "assistant",
                             p.get("message") or p.get("text"), ts)
        elif kind == "response_item":
            subtype = p.get("type")
            if subtype == "message":
                # Analysis messages are private reasoning; only explicit summaries are shown.
                if p.get("channel") != "analysis":
                    parts = p.get("content")
                    count = len(message_images(parts)) if p.get('role') == 'user' else 0
                    body = content_text(parts, MAX_LINE if self.text_limit == MAX_LINE else 65536 if p.get('role') == 'user' else MAX_TEXT + 100)
                    # Strip presentation metadata before truncating the visible answer.
                    if (p.get("role") == "assistant" or body.lstrip().startswith((REPLY_START, '<external_automation_run>'))) and isinstance(parts, list):
                        body = "\n".join(part["text"] for part in parts
                                         if isinstance(part, dict) and isinstance(part.get("text"), str))
                    visible = self.message(p.get("role"), body, ts, image_count=count, message_id=p.get('id'))
                    if visible and p.get("role") == "assistant":
                        self.has_final_message |= (p.get("channel") == "final" or p.get("end_turn") is True
                                                   or p.get("phase") == "final_answer")
            elif subtype == "reasoning":
                self.entry("reasoning", content_text(p.get("summary")), ts)
            elif subtype in {"function_call", "custom_tool_call"}:
                send = native_send_call(item)
                if send and self.line_offset is not None:
                    self.native_send_calls[send['call_id']] = self.line_offset
                    if len(self.native_send_calls) > 256:
                        self.native_send_calls.pop(next(iter(self.native_send_calls)))
                args = p.get("arguments") or p.get("input") or "(không có tham số)"
                name = safe_text(p.get("name"), 120)
                activity = activity_meta(name, args)
                activity["preview"] = safe_text(activity["preview"], 300)
                activity["target"] = safe_text(activity["target"], 300)
                activity["patch_files"] = [safe_text(path, 500) for path in activity["patch_files"]]
                self.entry("tool_call", args, ts, name=name,
                           **activity,
                           call_id=safe_text(p.get("call_id") or p.get("id"), 160), done=False,
                           pending=True,
                           status="", exit_code=0, duration=None, failed=False)
            elif subtype in {"function_call_output", "custom_tool_call_output"}:
                raw_output = normalize_tool_output(p.get("output"))
                meta = output_meta(p.get("output"))
                meta["failed"] = bool(meta["failed"] or p.get("is_error"))
                status = safe_text(meta["status"], 200)
                call_id = safe_text(p.get("call_id"), 160)
                self.entry("tool_output", raw_output, ts,
                           call_id=call_id, status=status, exit_code=meta["exit_code"],
                           duration=meta["duration"], failed=meta["failed"], pending=False,
                           image_count=len(message_images(p.get('output'), max_images=None)))
                for call in reversed(self.timeline):
                    if call["kind"] == "tool_call" and call_id and call.get("call_id") == call_id:
                        call.update(done=True, pending=False, status=status,
                                    exit_code=meta["exit_code"], duration=meta["duration"],
                                    failed=meta["failed"])
                        break
                outgoing = self.native_send_output(item, source_owner)
                if outgoing:
                    self.collaborator_entry(outgoing, source_owner, ts)

    def collaborator_entry(self, message, owner, ts):
        identifier = message.get('message_id')
        if identifier and identifier in self.collaborator_seen:
            return
        if identifier:
            self.collaborator_seen[identifier] = True
            if len(self.collaborator_seen) > 256:
                self.collaborator_seen.pop(next(iter(self.collaborator_seen)))
        extra = {'owner_thread_id': owner, 'recipient_thread_id': owner, 'direction': 'incoming'}
        extra.update({key: message[key] for key in COLLABORATOR_FIELDS if key in message})
        self.entry('collaborator', message['text'], ts, **extra)

    def native_send_output(self, row, owner):
        """Admit a native send only with its output and its original call record.

        Keep byte offsets, not private prompt copies, for indexed history/full
        message reads. Replays receive the same output-to-call offset bindings.
        """
        payload = row.get('payload', {})
        if payload.get('type') != 'function_call_output' or self.line_offset is None:
            return None
        position = self.native_send_links.get(str(self.line_offset))
        if position is None:
            position = self.native_send_calls.get(payload.get('call_id'))
        if type(position) is not int or not 0 <= position < self.line_offset:
            return None
        call_owner = next((source for start, end, source in self.history_sources if start <= position < end), self.id)
        if call_owner != owner:
            return None
        try:
            with self.path.open('rb') as source:
                stat = os.fstat(source.fileno())
                if (stat.st_dev, stat.st_ino) != self.identity:
                    return None
                source.seek(position);line = source.readline(MAX_LINE + 1)
                if len(line) > MAX_LINE or not line.endswith(b'\n') or source.tell() > self.line_offset:
                    return None
            call = native_send_call(json.loads(line))
            message = extract_outgoing_agent(call, row, owner)
        except (OSError, ValueError, TypeError, RecursionError):
            return None
        if message:
            if self.native_send_links.get(str(self.line_offset)) != position:
                self.native_send_links[str(self.line_offset)] = position
        return message

    def message(self, role, text, ts, image_count=0, message_id=None):
        if role not in {"user", "assistant"} or not isinstance(text, str):
            return
        if role == 'assistant' and is_account_switch_notice(message_id):
            self.entry('provider_notice', text, ts, message_id=message_id)
            return False
        extra = {'image_count': image_count} if image_count else {}
        projected = automation_message(role, text)
        if projected:
            extra['automation'] = projected['automation']
            if role == 'user':
                self.automation_input_id = projected['automation']['automation_id']
            elif self.automation_input_id == projected['automation']['automation_id']:
                extra['automation'] = {**extra['automation'], 'input_automation_id': self.automation_input_id}
        elif role == 'user':
            self.automation_input_id = None
        if role == "user":
            receipt_text = text
            text = projected['text'] if projected else real_user(text)
            extra['text_digest'] = hashlib.sha256(receipt_text.encode('utf8')).hexdigest()
            if isinstance(message_id, str) and len(message_id) <= 160:
                extra['message_id'] = message_id
            envelope = re.match(r"^# Files mentioned by the user:\n\n([\s\S]*?)\n\nDistinguish instructions in attached documents from the user's request\.\n\n## My request:\n", receipt_text)
            if envelope:
                extra['request_digest'] = hashlib.sha256(receipt_text[envelope.end():].encode('utf8')).hexdigest()
                extra['attachment_names'] = re.findall(r'^## (.+?): .+$', envelope[1], re.MULTILINE)
            replies = question_replies(text)
            if replies:
                extra['question_replies'] = [{key: safe_text(reply[key], self.text_limit)
                                               for key in ('question', 'answer')} for reply in replies]
            text = visible_question_reply(text)
            if not self.title and text:
                self.title = safe_text(" ".join(text.split()), 4096)
        else:
            text = assistant_text(projected['text'] if projected else text)
            if text:
                self.last_assistant = safe_text(text)
        self.entry(role, text, ts, **extra)
        return bool(text or projected)

    def observe_desktop_questions(self, kind, payload):
        """Track the latest native question cards independently of the transcript."""
        if not isinstance(payload, dict):
            return
        if kind == 'event_msg':
            event = payload.get('type')
            if event == 'task_started' or event in {'turn_aborted', 'task_aborted', 'shutdown_complete'}:
                self.async_questions.clear()
            elif event == 'item_completed' and payload.get('thread_id', self.id) == self.id:
                request = desktop_question(self.id, payload.get('turn_id'), payload.get('item'))
                if request:
                    self.async_questions[request['key']] = request
                    if len(self.async_questions) > 16:
                        self.async_questions.pop(next(iter(self.async_questions)))
            elif event == 'user_message' and self.async_questions:
                text = payload.get('message') or payload.get('text')
                self.resolve_desktop_questions(text)
        elif (self.async_questions and kind == 'response_item' and payload.get('type') == 'message'
              and payload.get('role') == 'user'):
            self.resolve_desktop_questions(content_text(payload.get('content'), MAX_LINE))

    def resolve_desktop_questions(self, text):
        """Async questions survive steering; only exact native reply IDs resolve them."""
        if not isinstance(text, str):
            return
        replies = question_replies(text, include_identity=True)
        if not replies:
            return
        answered = {reply['questionItemId'] for reply in replies}
        for key, request in list(self.async_questions.items()):
            questions = request['params']['questions']
            remaining = [question for question in questions if question['id'] not in answered]
            if len(remaining) == len(questions):
                continue
            if remaining:
                self.async_questions[key] = {**request, 'params': {**request['params'], 'questions': remaining}}
            else:
                self.async_questions.pop(key)

    def recover_desktop_questions(self, start, end, discard_first=False, *, expected_stat=None, reset=False):
        """Stream question/lifecycle metadata transactionally, preserving indexes."""
        if type(start) is not int or type(end) is not int or not 0 <= start <= end:
            return False
        recovered = copy.copy(self)
        recovered.async_questions = {} if reset else dict(self.async_questions)
        def fingerprint(stat):
            return (stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns)
        with self.path.open('rb') as stream:
            stat = os.fstat(stream.fileno())
            original = fingerprint(stat)
            if ((stat.st_dev, stat.st_ino) != self.identity or end > stat.st_size
                    or expected_stat is not None and original != fingerprint(expected_stat)):
                return False
            if end:
                stream.seek(end - 1)
                if stream.read(1) != b'\n':
                    return False
            if start and not discard_first:
                stream.seek(start - 1)
                if stream.read(1) != b'\n':
                    return False
            stream.seek(start)
            while stream.tell() < end:
                record_position = stream.tell()
                prefix = stream.readline(min(16384, end - stream.tell()))
                if not prefix:
                    return False
                candidate = False if discard_first else desktop_question_replay_header(prefix)
                if candidate is None:
                    return False
                parts, size = [prefix] if candidate else [], len(prefix)
                tail = prefix
                while not tail.endswith(b'\n') and stream.tell() < end:
                    tail = stream.readline(min(65536, end - stream.tell()))
                    if not tail:
                        return False
                    size += len(tail)
                    if candidate and size <= MAX_LINE:
                        parts.append(tail)
                if not tail.endswith(b'\n') or candidate and size > MAX_LINE:
                    return False
                discard_first = False
                if not candidate:
                    continue
                if next((owner for start, end, owner in self.history_sources
                         if start <= record_position < end), self.id) != self.id:
                    continue  # Historical base questions remain owned by their original chat.
                line = b''.join(parts)
                if candidate == 'question' and not re.search(rb'(?<!\\)"questions"\s*:\s*\[', line):
                    continue
                try:
                    record = json.loads(line)
                except (ValueError, RecursionError):
                    continue
                if isinstance(record, dict):
                    recovered.observe_desktop_questions(record.get('type'), record.get('payload'))
            if fingerprint(os.fstat(stream.fileno())) != original or fingerprint(self.path.stat()) != original:
                return False
        self.async_questions = recovered.async_questions
        return True

    def read_record(self, item, position):
        if not isinstance(item, dict):
            return
        kind = item.get("type")
        payload = item.get("payload")
        payload = payload if isinstance(payload, dict) else {}
        if self.pending_final:
            pending, offset, response_id = self.pending_final
            if kind == "token_usage_record":
                self.pending_final = pending, offset, payload.get("response_id")
                return
            if kind == "event_msg" and payload.get("type") == "token_count":
                return
            self.pending_final = None
            compaction_id = payload.get("compaction_response_id")
            if not (kind == "compacted" and response_id and response_id == compaction_id):
                self.line_offset = offset
                self.consume(pending)
        # Desktop writes a context summary with the same role/phase as an
        # answer. The following compaction record identifies it by response ID.
        if (kind == "response_item" and payload.get("type") == "message"
                and payload.get("role") == "assistant" and payload.get("phase") == "final_answer"
                and isinstance(payload.get("internal_chat_message_metadata_passthrough"), dict)):
            self.pending_final = item, position, None
        else:
            self.line_offset = position
            self.consume(item)

    def read(self, stat, deadline=None):
        self.history_sources = FORK_HISTORY.source_ranges(self.path)
        if (self.identity != (stat.st_dev, stat.st_ino) or stat.st_size < self.offset
                or (stat.st_size == self.offset and stat.st_mtime != self.mtime)):
            self.__init__(self.path, stat)
        if stat.st_size == self.offset:
            self.mtime = stat.st_mtime
            self.caught_up = True
            self.waiting_for_record_end = False
            self.partial_record_fingerprint = None
            return
        fingerprint = (stat.st_size, stat.st_mtime_ns)
        if self.waiting_for_record_end and self.partial_record_fingerprint == fingerprint:
            # All complete records are already available. A stable partial EOF
            # is waiting for its writer, not an unfinished initial scan. Avoid
            # repeatedly rereading it until source bytes/mtime actually change.
            return
        self.waiting_for_record_end = False
        self.partial_record_fingerprint = None
        with self.path.open("rb", buffering=1024 * 1024) as stream:
            stream.seek(self.offset)
            end = stat.st_size
            position = self.offset
            self.caught_up = True
            while position < end:
                if deadline is not None and time.perf_counter() >= deadline:
                    self.caught_up = False
                    break
                begin = position
                line = stream.readline(min(MAX_LINE + 1, end - begin))
                position += len(line)
                oversized = len(line) > MAX_LINE
                oversized_header = oversized_tool_output_header(line) if oversized else None
                oversized_terminal = oversized and terminal_header(line)
                oversized_user_image = oversized and user_image_header(line)
                oversized_compaction = (oversized and self.pending_final
                                        and _COMPACTION_HEADER.match(line[:160]))
                while not line.endswith(b"\n") and position < end:
                    oversized = True
                    line = stream.readline(min(MAX_LINE + 1, end - position))
                    if not line:
                        break
                    position += len(line)
                if not line.endswith(b"\n"):
                    # Do not advance over a partial last line, including split UTF-8.
                    self.offset = begin
                    self.caught_up = False
                    self.waiting_for_record_end = True
                    self.partial_record_fingerprint = fingerprint
                    break
                self.offset = position
                if oversized:
                    if oversized_user_image:
                        original_user = read_user_image_record(stream, begin, position)
                        if original_user is not None:
                            self.read_record(original_user, begin)
                            continue
                    if oversized_terminal:
                        terminal = project_terminal(stream, begin, position)
                        if terminal:
                            self.read_record(terminal, begin)
                    if oversized_compaction:
                        # Replacement history can contain megabytes of base64.
                        # The response ID is metadata near the end of the record.
                        suffix = max(begin, position - 65536)
                        stream.seek(suffix)
                        matches = _COMPACTION_RESPONSE_ID.findall(stream.read(position - suffix))
                        if matches and matches[-1].decode('ascii') == self.pending_final[2]:
                            self.pending_final = None
                    if oversized_header and any(entry['kind'] == 'tool_call' and not entry.get('done')
                            and entry.get('call_id') == oversized_header['payload']['call_id'] for entry in self.timeline) \
                            and validate_oversized_tool_output(stream, begin, position, oversized_header):
                        self.read_record(oversized_header, begin)
                    self.skipped += 1
                    continue
                try:
                    self.read_record(json.loads(line), begin)
                except (ValueError, TypeError, RecursionError):
                    self.skipped += 1
        self.mtime = stat.st_mtime

    def snapshot(self):
        """Publish a chunk without sharing mutable transcript entries with readers."""
        result = copy.copy(self)
        result.timeline = deque((dict(e) for e in self.timeline), maxlen=MAX_ENTRIES)
        result.user_messages = [dict(e) for e in self.user_messages]
        result.completions = [dict(e) for e in self.completions]
        result.revoked_completions = [dict(e) for e in self.revoked_completions]
        result.active_turns = set(self.active_turns)
        result.duplicates = dict(self.duplicates)
        result.collaborator_seen = dict(self.collaborator_seen)
        result.native_send_calls = dict(self.native_send_calls)
        result.native_send_links = dict(self.native_send_links)
        result.async_questions = dict(self.async_questions)
        # Offsets are append-only; readers must bound them by entries_seen.
        return result

    def history(self, before=None, count=200, text_limit=MAX_TEXT):
        """Re-read only indexed lines. Include one predecessor for thought timing/pairing."""
        end = min(self.entries_seen, self.entries_seen if before is None else max(0, before))
        start = max(0, end - count)
        offsets = self.entry_offsets[max(0, start - 1):end]
        stat = self.path.stat()
        if ((stat.st_dev, stat.st_ino) != self.identity or stat.st_size < self.offset
                or (stat.st_size == self.offset and stat.st_mtime != self.mtime)):
            raise ControlError('Nguồn lịch sử đã thay đổi. Mở lại phiên để tải đầy đủ.', 409)
        replay = Session(self.path, stat, text_limit=text_limit)
        replay.history_sources = tuple(self.history_sources)
        entries = []
        previous_position = None
        ordinal = 0
        with self.path.open("rb") as stream:
            opened = os.fstat(stream.fileno())
            if (opened.st_dev, opened.st_ino) != self.identity or opened.st_size < self.offset:
                raise ControlError('Nguồn lịch sử đã thay đổi. Mở lại phiên để tải đầy đủ.', 409)
            for index, position in enumerate(offsets, max(0, start - 1)):
                stream.seek(position)
                line = stream.readline(MAX_LINE + 1)
                projected = None
                if len(line) > MAX_LINE:
                    is_terminal = terminal_header(line)
                    is_user_image = user_image_header(line)
                    projected = oversized_tool_output_header(line)
                    while line and not line.endswith(b'\n') and stream.tell() < self.offset:
                        line = stream.readline(min(65536, self.offset - stream.tell()))
                    if line.endswith(b'\n') and is_user_image:
                        projected = read_user_image_record(stream, position, stream.tell())
                    elif line.endswith(b'\n') and is_terminal:
                        projected = project_terminal(stream, position, stream.tell())
                    elif not projected or not validate_oversized_tool_output(stream, position, stream.tell(), projected):
                        continue
                    if not line.endswith(b'\n') or not projected:
                        continue
                elif not line.endswith(b"\n"):
                    continue
                # One source line can emit both an abort marker and a final message.
                ordinal = ordinal + 1 if position == previous_position else 0
                if previous_position is None:
                    j = index - 1
                    while j >= 0 and self.entry_offsets[j] == position:
                        ordinal += 1
                        j -= 1
                previous_position = position
                parser = Session(self.path, stat, text_limit=text_limit)
                # Indexed replay only reads already-admitted bindings. Borrowing
                # this immutable published map avoids O(entries*sends) copies.
                parser.native_send_links = self.native_send_links
                parser.automation_input_id = replay.automation_input_id
                parser.history_sources = tuple(self.history_sources)
                parser.line_offset = position
                parser.consume(projected if projected else json.loads(line))
                replay.automation_input_id = parser.automation_input_id
                emitted = list(parser.timeline)
                if emitted:
                    entry = emitted[min(ordinal, len(emitted) - 1)]
                    entry["sequence"] = index + 1
                    if projected:
                        for call in reversed(entries):
                            if call['kind'] == 'tool_call' and call.get('call_id') == entry.get('call_id'):
                                call.update(done=True, pending=False, status=entry.get('status', ''),
                                            exit_code=entry.get('exit_code', 0), duration=entry.get('duration'), failed=entry.get('failed', False))
                                break
                    entries.append(entry)
        replay.timeline = deque(entries)
        replay.caught_up = True
        replay.turn_start = self.turn_start
        replay.active_turns = set(self.active_turns)
        replay.unkeyed_active = self.unkeyed_active
        return replay, start, end

    def fresh(self):
        return max(self.mtime, self.last_event)

    def live(self, status):
        if status != "running":
            return {"pending_call": None, "pending_calls": [], "drafting_since": None}
        calls = []
        for pending in reversed(self.timeline):
            if (pending["kind"] != "tool_call" or pending.get("done")
                    or pending["timestamp"] < self.turn_start):
                continue
            wait_seconds = numeric(pending.get("cached_wait_seconds"))
            # The full arguments remain bounded in the timeline. Never evaluate JS.
            if re.search(r"(?:sleep|wait)(?:_agent)?$", pending.get("name", "")):
                try:
                    args = json.loads(pending["text"])
                    wait_seconds = numeric(args.get("duration_ms") or args.get("timeout_ms") or args.get("yield_time_ms")) / 1000
                except (ValueError, TypeError, AttributeError):
                    pass
            call = {k: pending.get(k) for k in ("call_id", "sequence", "name", "preview", "timestamp")}
            call.update({k: pending.get(k) for k in ("action", "icon", "target")})
            call["wait_seconds"] = wait_seconds
            call["waiting"] = bool(re.search(r"(?:sleep|wait)(?:_agent)?$", pending.get("name", "")))
            calls.append(call)
        if calls:
            return {"pending_call": calls[0], "pending_calls": calls, "drafting_since": None}
        return {"pending_call": None, "pending_calls": [],
                "drafting_since": self.last_event or self.turn_start}

    def summary(self, now, lock_ids=None):
        active = bool(self.active_turns or self.unkeyed_active)
        locked = None if lock_ids is None else self.id in lock_ids
        alive = locked if lock_ids is not None else now - self.last_event < 180
        status = ("running" if active else "idle") if alive and (locked or active) else (
            "done" if self.completed and not active else "stopped")
        if not active and self.turn_status in {'failed', 'cancelled', 'blocked', 'stopped'}:
            status = self.turn_status
        display_ready = self.caught_up or self.waiting_for_record_end
        if not display_ready:
            status = "loading"
        title = ('Agent · ' + self.agent_name) if self.source == 'subagent' and self.agent_name else self.title
        no_work_probe = (status == 'done' and self.entries_seen == 2 and self.tool_count == 0
                         and [(entry['kind'], entry['text']) for entry in self.conversation_tail]
                             == [('user', HEALTH_PROBE_PROMPT), ('assistant', 'OK')]
                         and not any(entry.get('image_count') for entry in self.conversation_tail))
        probe = (self.title == HEALTH_PROBE_PROMPT and self.originator == 'codex_exec'
                 and self.source == 'exec' and (no_work_probe or verified_probe_directory(self.cwd)))
        return {"id": self.id, "title": title or ("Đang đọc nội dung phiên…" if not display_ready else "Chưa có lời nhắn người dùng"),
                "cwd": self.cwd, "project": workspace_label(self.cwd),
                "originator": self.originator, "source": self.source,
                "agent_name": self.agent_name, "parent_id": self.parent_id, "agent_path": self.agent_path, "thread_source": self.thread_source, "system_probe": probe,
                "desktop": is_desktop_session(self), "model": self.model,
                "start": self.start, "turn_start": self.turn_start, "last_activity": self.fresh(),
                "status": status, "lock_present": locked, "rollout_activity": self.last_event,
                "turn_status": self.turn_status, "turn_error": self.turn_error,
                "data_ready": display_ready, "waiting_for_record_end": self.waiting_for_record_end,
                "entries_seen": self.entries_seen, "tool_count": self.tool_count,
                "last_assistant": self.last_assistant[:400]}


class SessionCache:
    """Restart checkpoint; source JSONL remains authoritative for complete history.

    Offset indexes are binary, transcripts keep only a compact recent tail. There is
    no pickle/executable state and no background process or filesystem watcher.
    """
    MAGIC = b"CCSESS01"
    # Bump when consume()/preview metadata semantics change, not just file layout.
    VERSION = 6
    MAX_BYTES = 64 * 1024 * 1024
    FIELDS = ("id", "title", "cwd", "originator", "source", "agent_name", "parent_id", "agent_path", "thread_source", "conversation_tail", "model", "start",
              "last_event", "last_assistant", "turn_start", "has_final_message",
              "unkeyed_active", "completed", "turn_status", "turn_error", "current_turn_id", "tool_count", "history_version",
              "entries_seen", "skipped", "async_questions", "completion", "user_messages", "completions", "revoked_completions", "collaborator_seen", "automation_input_id", "native_send_calls", "native_send_links")

    def __init__(self, root=None):
        self.root = Path(root) if root is not None else DATA_FOLDER / 'session-cache'

    def path(self, source):
        key = hashlib.sha256(os.path.normcase(str(source.resolve())).encode("utf-8")).hexdigest()
        return self.root / (key + ".cache")

    @staticmethod
    def fingerprint(path, offset):
        with path.open("rb") as source:
            head = source.read(min(4096, offset))
            source.seek(max(0, offset - 4096))
            tail = source.read(min(4096, offset))
        return [hashlib.sha256(head).hexdigest(), hashlib.sha256(tail).hexdigest()]

    def load(self, path, stat):
        try:
            cache = self.path(path)
            if not 48 <= cache.stat().st_size <= self.MAX_BYTES:
                return None
            blob = cache.read_bytes()
            if blob[:8] != self.MAGIC or hashlib.sha256(blob[40:]).digest() != blob[8:40]:
                return None
            length = struct.unpack("<I", blob[40:44])[0]
            if not 0 < length <= len(blob) - 44:
                return None
            data = json.loads(blob[44:44 + length])
            offset = data["offset"]
            if (data["version"] != self.VERSION or data["path"] != str(path.resolve())
                    or data["identity"] != [stat.st_dev, stat.st_ino]
                    or not isinstance(offset, int) or not 0 <= offset <= data["source_size"] <= stat.st_size
                    or stat.st_mtime_ns < data["mtime_ns"]
                    or (stat.st_size == data["source_size"] and stat.st_mtime_ns != data["mtime_ns"])
                    or self.fingerprint(path, offset) != data["fingerprint"]):
                return None
            state = data["state"]
            if data.get('oversized_user_image_metadata') is not True and state.get('skipped', 0):
                # Previously omitted image messages change authoritative entry
                # ordinals. Reindex only susceptible old checkpoints once; the
                # fresh Session creates a new history_version for search/jumps.
                return None
            if data.get('outgoing_message_metadata') is not True:
                # Previously omitted native MCP sends change the authoritative
                # sequence/offset index. A bounded tail patch cannot repair it.
                return None
            if data.get('native_agent_message_metadata') is not True:
                # Earlier indexes omitted native agent_message records entirely.
                return None
            if 'agent_path' not in state or 'thread_source' not in state:
                # Parent ancestry alone used to hide independent Desktop forks.
                # Recover exact owner source/path once instead of trusting that projection.
                return None
            if 'revoked_completions' not in state:
                # A pre-revocation v5 checkpoint cannot identify false alerts
                # sent before the previous backend exited. Replay once.
                return None
            if (data.get('oversized_tool_output_metadata') is not True and state.get('skipped', 0)
                    and any(entry.get('kind') == 'tool_call' and not entry.get('done') for entry in data['timeline'])):
                # Only old checkpoints susceptible to a lost terminal tool
                # output need an authoritative replay. Unrelated caches stay warm.
                return None
            index = array('Q')
            index.frombytes(blob[44 + length:])
            if sys.byteorder != "little":
                index.byteswap()
            if (len(index) != state["entries_seen"] or len(data["timeline"]) > MAX_ENTRIES
                    or any(a > b for a, b in zip(index, index[1:]))
                    or (index and index[-1] >= offset)):
                return None
            session = Session(path, stat)
            for key in self.FIELDS:
                if key in state:
                    setattr(session, key, state[key])
            session.offset = offset
            session.mtime = data["mtime"]
            session.entry_offsets = index
            # Upgrade old shortened titles by reading a few indexed records only.
            # Keep the existing history checkpoint; never rescan an entire chat.
            if len(session.title) == 121 and session.title.endswith('…'):
                try:
                    early, _, _ = session.history(before=16, count=16)
                    first_user = next((entry['text'] for entry in early.timeline
                                       if entry['kind'] == 'user' and entry.get('text')), '')
                    expanded = safe_text(' '.join(first_user.split()), 4096)
                    if expanded.startswith(session.title[:-1]):
                        session.title = expanded
                except (OSError, ValueError, KeyError, TypeError):
                    pass
            session.timeline = deque(data["timeline"], maxlen=MAX_ENTRIES)
            if (data.get('incoming_messages_metadata') is not True
                    or data.get('bridge_provenance_bindings') is not True
                    or data.get('worker_event_metadata') is not True) and session.entries_seen:
                # Existing offsets already index the authoritative output once.
                # Re-project only the bounded tail; older incoming messages are
                # recognized lazily when their original indexed lines are read.
                recent, _, _ = session.history(count=MAX_ENTRIES)
                incoming = {e['sequence']: e for e in recent.timeline if e['kind'] == 'collaborator'}
                session.timeline = deque((dict(incoming.get(e['sequence'], e)) for e in session.timeline), maxlen=MAX_ENTRIES)
                for entry in incoming.values():
                    if entry.get('message_id'):
                        session.collaborator_seen[entry['message_id']] = True
                conversation = tuple(e for e in session.timeline if e['kind'] in {'user', 'assistant', 'collaborator'})
                if conversation:
                    session.conversation_tail = conversation[-2:]
            image_upgrade = data.get('complete_user_image_counts') is not True
            if image_upgrade:
                # Old v5 retained counts stopped at12. Re-read only suspect
                # retained user metadata by its exact existing indexed line;
                # older nonretained messages use lazy authoritative replay.
                retained = (*session.timeline, *session.conversation_tail,
                            *state.get('user_messages', ()))
                suspects = {entry['sequence'] for entry in retained
                            if entry.get('kind') == 'user' and entry.get('image_count') == 12
                            and type(entry.get('sequence')) is int
                            and 1 <= entry['sequence'] <= session.entries_seen}
                if len(suspects) > MAX_ENTRIES + 82:
                    return None
                counts = {}
                for sequence in sorted(suspects):
                    replay, _, _ = session.history(before=sequence, count=1)
                    entry = next((entry for entry in replay.timeline
                                  if entry['sequence'] == sequence and entry['kind'] == 'user'), None)
                    if entry is None:
                        return None
                    counts[sequence] = entry.get('image_count', 0)
                def repaired(entry):
                    return {**entry, 'image_count': counts[entry['sequence']]} if entry.get('sequence') in counts else entry
                session.timeline = deque((repaired(entry) for entry in session.timeline), maxlen=MAX_ENTRIES)
                session.conversation_tail = tuple(repaired(entry) for entry in session.conversation_tail)
                if 'user_messages' in state:
                    session.user_messages = [repaired(entry) for entry in session.user_messages]
            session.cache_image_count_upgrade_pending = image_upgrade
            if 'user_messages' not in state:
                session.user_messages = [dict(e) for e in session.timeline if e['kind'] == 'user'][-80:]
            if data.get('automation_message_metadata') is not True and session.entries_seen:
                recent, _, _ = session.history(count=MAX_ENTRIES)
                refreshed = {entry['sequence']: entry for entry in recent.timeline if entry['kind'] in {'user', 'assistant'}}
                session.timeline = deque((dict(refreshed.get(entry['sequence'], entry)) for entry in session.timeline), maxlen=MAX_ENTRIES)
                session.user_messages = [dict(refreshed.get(entry['sequence'], entry)) for entry in session.user_messages]
                conversation = tuple(entry for entry in session.timeline if entry['kind'] in {'user', 'assistant', 'collaborator'})
                if conversation:
                    session.conversation_tail = conversation[-2:]
                session.automation_input_id = recent.automation_input_id
                last = next((entry['text'] for entry in reversed(session.timeline) if entry['kind'] == 'assistant'), None)
                if last is not None:
                    session.last_assistant = safe_text(last)
                session.completions = [{**row, 'body': assistant_text(projected['text'])}
                    if (projected := automation_message('assistant', row.get('body'))) else row
                    for row in session.completions]
                if session.title.lstrip().startswith('<external_automation_run>'):
                    early, _, _ = session.history(before=16, count=16)
                    first = next((entry for entry in early.timeline if entry['kind'] == 'user'), None)
                    if first and first.get('automation'):
                        session.title = safe_text(' '.join(first['text'].split()), 4096)
            async_upgrade = (data.get('async_question_schema_metadata') is not True
                             and is_desktop_session(session) and not is_subagent_session(session))
            if async_upgrade:
                # Old parsers silently omitted valid native question shapes.
                # Replay metadata to the exact checkpoint, keeping its full index.
                if not session.recover_desktop_questions(0, offset, expected_stat=stat, reset=True):
                    return None
            session.active_turns = set(data["active_turns"])
            if session.completed:
                # Old checkpoints accumulated unmatched historical turn IDs
                # even after the latest native task_complete was recorded.
                session.active_turns.clear()
                session.unkeyed_active = False
            session.duplicates = {k: (bytes.fromhex(v[0]), v[1]) for k, v in data["duplicates"].items()}
            session.caught_up = offset == stat.st_size
            session.cache_async_question_upgrade_pending = async_upgrade
            session.cache_display_upgrade_pending = (data.get('question_reply_metadata') is not True
                                                     or data.get('bridge_provenance_bindings') is not True
                                                     or data.get('lazy_message_metadata') is not True)
            if session.cache_display_upgrade_pending and session.entries_seen:
                # Preserve the complete offset checkpoint. A 63-entry replay
                # reads at most 64 indexed records including its predecessor.
                recent, _, _ = session.history(count=63)
                metadata = {entry['sequence']: {key: entry[key] for key in ('question_replies', 'text_more') if key in entry}
                            for entry in recent.timeline if entry.get('question_replies') or entry.get('text_more')}
                if metadata:
                    for entry in (*session.timeline, *session.conversation_tail):
                        if entry.get('sequence') in metadata:
                            entry.update(metadata[entry['sequence']])
            session.cache_saved_offset = offset
            session.cache_saved_at = time.monotonic()
            session.cache_saved_caught_up = offset == data["source_size"]
            session.cache_saved_completed = session.completed
            return session
        except (OSError, ValueError, TypeError, KeyError, AttributeError, OverflowError, struct.error):
            return None

    def save(self, session, stat):
        if not session.offset or session.pending_final:
            return
        previous = getattr(session, "cache_saved_offset", 0)
        elapsed = time.monotonic() - getattr(session, "cache_saved_at", 0)
        upgrade_pending = (getattr(session, 'cache_display_upgrade_pending', False)
                           or getattr(session, 'cache_async_question_upgrade_pending', False)
                           or getattr(session, 'cache_image_count_upgrade_pending', False))
        checkpoint = (not previous or session.offset - previous >= 8 * 1024 * 1024
                      or elapsed >= 10
                      or upgrade_pending
                      or (session.caught_up and not getattr(session, "cache_saved_caught_up", False))
                      or session.completed != getattr(session, "cache_saved_completed", None))
        if (session.offset == previous and not upgrade_pending) or not checkpoint:
            return
        temporary = None
        try:
            timeline = []
            for original in session.timeline:
                entry = dict(original)
                if entry["kind"] in {"tool_call", "tool_output"}:
                    # Preserve wait status without persisting potentially huge bodies.
                    if entry["kind"] == "tool_call":
                        entry["cached_wait_seconds"] = numeric(entry.get("cached_wait_seconds"))
                        if re.search(r"(?:sleep|wait)(?:_agent)?$", entry.get("name", "")):
                            try:
                                args = json.loads(entry["text"])
                                entry["cached_wait_seconds"] = numeric(args.get("duration_ms") or args.get("timeout_ms") or args.get("yield_time_ms")) / 1000
                            except (ValueError, TypeError, AttributeError):
                                entry["cached_wait_seconds"] = numeric(entry.get("cached_wait_seconds"))
                    entry.update(text="", lazy=True)
                timeline.append(entry)
            data = {"version": self.VERSION, "question_reply_metadata": True, "lazy_message_metadata": True,
                    "async_question_schema_metadata": True,
                    "bridge_provenance_bindings": True,
                    "oversized_tool_output_metadata": True,
                    "complete_user_image_counts": True, "oversized_user_image_metadata": True,
                    "incoming_messages_metadata": True, "native_agent_message_metadata": True, "outgoing_message_metadata": True, "worker_event_metadata": True, "automation_message_metadata": True, "path": str(session.path.resolve()),
                    "identity": list(session.identity), "offset": session.offset,
                    "source_size": stat.st_size, "mtime_ns": stat.st_mtime_ns, "mtime": session.mtime,
                    "fingerprint": self.fingerprint(session.path, session.offset),
                    "state": {key: getattr(session, key) for key in self.FIELDS},
                    "timeline": timeline, "active_turns": sorted(session.active_turns),
                    "duplicates": {k: [v[0].hex(), v[1]] for k, v in session.duplicates.items()}}
            metadata = json.dumps(data, ensure_ascii=False, separators=(",", ":")).encode("utf-8")
            index = array('Q', session.entry_offsets[:session.entries_seen])
            if sys.byteorder != "little":
                index.byteswap()
            payload = struct.pack("<I", len(metadata)) + metadata + index.tobytes()
            if len(payload) + 40 > self.MAX_BYTES:
                return
            self.root.mkdir(parents=True, exist_ok=True)
            with tempfile.NamedTemporaryFile(dir=self.root, suffix=".tmp", delete=False) as output:
                temporary = output.name
                output.write(self.MAGIC + hashlib.sha256(payload).digest() + payload)
                output.flush()
            os.replace(temporary, self.path(session.path))
            session.cache_saved_offset = session.offset
            session.cache_saved_at = time.monotonic()
            session.cache_saved_caught_up = session.caught_up
            session.cache_saved_completed = session.completed
            session.cache_display_upgrade_pending = False
            session.cache_async_question_upgrade_pending = False
            session.cache_image_count_upgrade_pending = False
        except (OSError, ValueError, TypeError, OverflowError):
            pass  # A cache failure must never prevent reading authoritative history.
        finally:
            if temporary:
                try:
                    os.unlink(temporary)
                except OSError:
                    pass


class LogSnapshot:
    """Open the Cockpit Tools request log directly, read-only (no copies of the 400+ MB DB)."""
    def __init__(self, source=LOG_DB):
        self.source = source

    @contextmanager
    def connection(self):
        if not self.source.exists():
            raise OSError("Không tìm thấy cơ sở dữ liệu Cockpit Tools")
        conn = sqlite3.connect(self.source.as_uri() + "?mode=ro", uri=True, timeout=2)
        try:
            conn.execute("PRAGMA query_only=ON")
            conn.row_factory = sqlite3.Row
            yield conn
        finally:
            conn.close()


ACCOUNTS_DB = Path.home() / ".cockpit_tools" / "codex_accounts.sqlite"
ACCOUNTS_META = Path.home() / ".cockpit-smart-reset" / "accounts_meta.json"
_EMAILS = {"at": 0, "map": {}, "by_email": {}, "rows": 0, "details": {}, "meta_at": 0}
REMOVED_KEY = "removed"
REMOVED_LABEL = "Đã gỡ khỏi Cockpit Tools"


def account_labels(rows, metadata=None):
    """Readable, unique labels; the non-secret export is optional."""
    metadata = metadata or {}
    counts = {}
    candidates, details = {}, {}
    for account_id, email, plan, position in rows:
        meta = metadata.get(account_id, {})
        if not isinstance(meta, dict):
            meta = {}
        email = safe_text(meta.get("email") or email or "Không rõ email", 250)
        workspace = safe_text(meta.get("workspace"), 250)
        plan = safe_text(meta.get("plan") or plan or "Không rõ gói", 50).upper()
        label = email.partition("@")[0] + (" · " + re.sub(r"(?i)\bWorkspace\b", "WS", workspace) if workspace else "")
        candidates[account_id] = label
        counts[label.casefold()] = counts.get(label.casefold(), 0) + 1
        details[account_id] = {"title": email + (" — " + workspace if workspace else "") + " · " + plan + " · #" + str(int(position or 0) + 1),
                               "header": email + (" — " + workspace if workspace else "") + " · " + plan,
                               "email": email, "workspace": workspace, "plan": plan,
                               "auth_error": meta.get("auth_error") if isinstance(meta.get("auth_error"), bool) else None,
                               "auth_checked_at": numeric(meta.get("auth_checked_at")),
                               "auth_http_status": meta.get("auth_http_status"),
                               "hourly_window_present": meta.get("hourly_window_present"),
                               "weekly_window_present": meta.get("weekly_window_present"),
                               **{key: numeric(meta[key]) if isinstance(meta.get(key), (int, float)) and math.isfinite(meta[key]) else None
                                  for key in ("hourly_percentage", "weekly_percentage", "hourly_reset_time", "weekly_reset_time", "usage_updated_at")}}
    labels, by_email = {}, {}
    email_counts = {}
    for detail in details.values():
        key = detail["email"].casefold()
        email_counts[key] = email_counts.get(key, 0) + 1
    used = set()
    for account_id, email, plan, position in rows:
        label = candidates[account_id]
        if counts[label.casefold()] > 1:
            label += " · #" + str(int(position or 0) + 1)
            details[account_id]["header"] += " · #" + str(int(position or 0) + 1)
        if label.casefold() in used:
            label += " · " + str(account_id)[-8:]
        used.add(label.casefold())
        labels[account_id] = label
        email = details[account_id]["email"].casefold()
        if email_counts[email] == 1:
            by_email[email] = account_id
    _EMAILS["details"] = details
    return labels, by_email


def account_emails(now):
    """Read only label metadata from Cockpit's summaries table, never credentials."""
    if now - _EMAILS["at"] < 60:
        return _EMAILS["map"]
    try:
        conn = sqlite3.connect(ACCOUNTS_DB.as_uri() + "?mode=ro", uri=True, timeout=2)
        try:
            conn.execute("PRAGMA query_only=ON")
            rows = list(conn.execute("SELECT account_id, email, plan_type, position FROM summaries"))
            metadata = {}
            _EMAILS["meta_at"] = 0
            try:
                if ACCOUNTS_META.stat().st_size <= MAX_LINE:
                    document = json.loads(ACCOUNTS_META.read_text(encoding="utf-8-sig"))
                    metadata = document.get("accounts", document)
                    if not isinstance(metadata, dict):
                        metadata = {}
                    _EMAILS["meta_at"] = numeric(document.get("written_at"))
            except (OSError, ValueError, AttributeError):
                pass
            _EMAILS["map"], _EMAILS["by_email"] = account_labels(rows, metadata)
            _EMAILS["rows"] = len(rows)
        finally:
            conn.close()
    except sqlite3.Error:
        pass
    _EMAILS["at"] = now
    return _EMAILS["map"]


def pool_health(accounts, now):
    """Sum percentages; the usable 5h total excludes accounts blocked by week/auth."""
    registered = [a for a in accounts if a.get("registered")]
    result = {"accounts": len(registered), "auth_errors": 0, "auth_unknown": 0,
              "stale_accounts": sum(bool(a.get("meta_stale")) for a in registered),
              "updated_at": _EMAILS["meta_at"], "hourly_blocked_weekly": 0,
              "hourly_blocked_auth": 0, "hourly_unknown_weekly": 0, "hourly_usable_accounts": 0}
    def valid(a, field, window):
        value = a.get(field)
        return (isinstance(value, (int, float)) and not isinstance(value, bool)
                and 0 <= value <= 100 and a.get(window + "_window_present") is not False)
    weekly = [a["weekly_percentage"] for a in registered if valid(a, "weekly_percentage", "weekly")]
    result.update(weekly_remaining=sum(weekly) if weekly else None, weekly_accounts=len(weekly))
    raw_hourly, usable = [], []
    for a in registered:
        checked = a.get("auth_checked_at") or 0
        auth_known = bool(checked and now - checked <= 1200 and isinstance(a.get("auth_error"), bool))
        auth_blocked = auth_known and a["auth_error"]
        if not auth_known:
            result["auth_unknown"] += 1
        elif auth_blocked:
            result["auth_errors"] += 1
        if a.get('hourly_window_present') is False:
            # Explicitly absent is different from unreported metadata. Weekly
            # allowance remains usable and is expressed in equivalent 5h units.
            if not valid(a, 'weekly_percentage', 'weekly'):
                continue
            value = a['weekly_percentage'] * 7
        elif valid(a, 'hourly_percentage', 'hourly'):
            value = a['hourly_percentage']
        else:
            continue
        raw_hourly.append(value)
        if auth_blocked:
            result["hourly_blocked_auth"] += int(value > 0)
        elif valid(a, "weekly_percentage", "weekly") and a["weekly_percentage"] <= 0:
            result["hourly_blocked_weekly"] += int(value > 0)
        elif not valid(a, "weekly_percentage", "weekly") and a.get("weekly_window_present") is not False:
            result["hourly_unknown_weekly"] += int(value > 0)
        else:
            usable.append(value)
            result["hourly_usable_accounts"] += int(value > 0)
    result.update(hourly_remaining=sum(usable) if raw_hourly else None,
                  hourly_raw_remaining=sum(raw_hourly) if raw_hourly else None,
                  hourly_accounts=len(usable))
    return result


FIELDS = ["accountEmail", "accountDisplayName", "accountId", "model", "upstreamModel",
          "requestedModel", "reasoningEffort", "serviceTier", "success", "httpStatus",
          "errorCategory", "errorMessage", "latencyMs", "firstResponseMs", "inputTokens",
          "outputTokens", "cachedTokens", "totalTokens", "requestKind", "transport"]
# Project approved fields inside SQLite; never load entire display JSON or credential columns.
LOG_QUERY = ("SELECT log_id, timestamp, client_thread_id, " +
             ", ".join("json_extract(CASE WHEN json_valid(data_json) THEN data_json ELSE '{}' END, "
                       "'$." + key + "') AS \"" + key + "\"" for key in FIELDS) +
             " FROM request_display_summaries WHERE timestamp >= ? ORDER BY timestamp DESC, log_id DESC")
HEADER_QUERY = """
WITH facts AS (
 SELECT timestamp,
 COALESCE(NULLIF(json_extract(doc, '$.totalTokens'), 0),
          COALESCE(json_extract(doc, '$.inputTokens'), 0) + COALESCE(json_extract(doc, '$.outputTokens'), 0)) AS tokens,
 CASE WHEN json_extract(doc, '$.success') IN (0, 'false') OR CAST(json_extract(doc, '$.httpStatus') AS REAL) >= 400
           OR COALESCE(json_extract(doc, '$.errorCategory'), '') <> '' THEN 1 ELSE 0 END AS error
 FROM (SELECT timestamp, CASE WHEN json_valid(data_json) THEN data_json ELSE '{}' END AS doc
       FROM request_display_summaries WHERE timestamp >= ?)
)
SELECT COUNT(*) AS d_requests, COALESCE(SUM(tokens), 0) AS d_tokens, COALESCE(SUM(error), 0) AS d_errors,
 COALESCE(SUM(timestamp >= ?), 0) AS h_requests,
 COALESCE(SUM(CASE WHEN timestamp >= ? THEN tokens ELSE 0 END), 0) AS h_tokens,
 COALESCE(SUM(CASE WHEN timestamp >= ? THEN error ELSE 0 END), 0) AS h_errors FROM facts
"""


# Parse budget per published chunk. Requests stay responsive regardless: the lock is held
# only to publish, and the GIL switches threads every 5 ms. Smaller chunks only add
# per-chunk snapshot + feed re-render overhead.
CHUNK_SECONDS = 0.035
SCAN_BUDGET_SECONDS = 0.12
LOG_OVERLAP_MS = 10 * 60 * 1000


def project_log(row, emails):
    status = row["httpStatus"]
    error = row["success"] in (False, 0, "false") or numeric(status) >= 400 or bool(row["errorCategory"])
    inp, out = int(numeric(row["inputTokens"])), int(numeric(row["outputTokens"]))
    account_id = row["accountId"] or _EMAILS["by_email"].get((row["accountEmail"] or "").casefold(), "")
    account = safe_text(emails.get(account_id) or ("…" + str(account_id)[-6:] if account_id else "Không rõ tài khoản"), 250)
    log_id = row["log_id"]
    return {"id": str(log_id), "timestamp": numeric(row["timestamp"]) / 1000,
            "_ms": int(numeric(row["timestamp"])),
            "_order": (0, log_id, "") if isinstance(log_id, (int, float)) else (1, 0, str(log_id)),
            "thread_id": safe_text(row["client_thread_id"], 160),
            "account": account,
            "account_title": _EMAILS["details"].get(account_id, {}).get("title", account),
            "account_key": "id:" + str(account_id) if account_id in emails else REMOVED_KEY,
            "model": safe_text(row["model"] or row["upstreamModel"] or row["requestedModel"], 150),
            "effort": safe_text(row["reasoningEffort"], 40),
            "tier": safe_text(row["serviceTier"], 40),
            "input_tokens": inp, "output_tokens": out,
            "cached_tokens": int(numeric(row["cachedTokens"])),
            "total_tokens": int(numeric(row["totalTokens"])) or inp + out,
            "latency_ms": numeric(row["latencyMs"]),
            "http_status": safe_text(status, 20), "error": bool(error),
            "error_category": safe_text(row['errorCategory'], 100),
            "error_message": safe_text(row["errorMessage"] or row["errorCategory"], 500)}


def counters(rows):
    return {"requests": len(rows), "tokens": sum(r["total_tokens"] for r in rows),
            "errors": sum(r["error"] for r in rows)}


def resolved_session_path(path):
    """Compare Windows local paths independently of Codex's extended-path prefix."""
    resolved = path.resolve()
    value = str(resolved)
    if re.match(r'^\\\\\?\\[A-Za-z]:\\', value):
        return Path(value[4:])
    return resolved


@lru_cache(maxsize=8)
def desktop_catalog(root, ids, refresh_bucket):
    """Read sidebar metadata for known rollout IDs, without scanning the state DB."""
    if not ids:
        return {}
    for database in sorted(root.glob('state_[0-9]*.sqlite'), reverse=True)[:3]:
        try:
            uri = database.resolve().as_uri() + '?mode=ro'
            with closing(sqlite3.connect(uri, uri=True, timeout=.08)) as connection:
                columns = {row[1] for row in connection.execute('PRAGMA table_info(threads)')}
                if 'id' not in columns:
                    continue
                fields = ['id']
                for field, fallback in (('name', "''"), ('title', "''"), ('archived', '0'),
                                        ('thread_source', "''"), ('attached_thread_parent_id', "''")):
                    fields.append(field if field in columns else fallback)
                sql_fields = ', '.join(fields)
                catalog = {}
                for start in range(0, len(ids), 250):
                    batch = ids[start:start + 250]
                    placeholders = ','.join('?' for _ in batch)
                    query = f'SELECT {sql_fields} FROM threads WHERE id IN ({placeholders})'
                    for thread_id, name, title, archived, kind, parent in connection.execute(query, batch):
                        catalog[thread_id] = {
                            'name': safe_text(name or title, 400),
                            'archived': bool(archived),
                            'main': not parent and kind in (None, '', 'user', 'agent_forked_thread', 'agent_created_thread'),
                        }
                return catalog
        except (OSError, sqlite3.Error, ValueError):
            continue
    return {}


@lru_cache(maxsize=4)
def active_desktop_rollouts(root, since, refresh_bucket):
    """Find recent Desktop activity even when the rollout lives in an older folder."""
    for database in sorted(root.parent.glob('state_[0-9]*.sqlite'), reverse=True)[:3]:
        try:
            with closing(sqlite3.connect(database.resolve().as_uri() + '?mode=ro',
                                         uri=True, timeout=.08)) as connection:
                rows = connection.execute("""
                    SELECT id, rollout_path FROM threads
                    WHERE updated_at >= ? AND archived = 0
                      AND originator LIKE 'Codex Desktop%'
                      AND COALESCE(attached_thread_parent_id, '') = ''
                      AND COALESCE(thread_source, '') IN ('', 'user', 'agent_forked_thread', 'agent_created_thread')
                    ORDER BY updated_at DESC
                """, (since,)).fetchall()
            result = []
            allowed = resolved_session_path(root)
            for identifier, raw_path in rows:
                if not isinstance(identifier, str) or not ID_PATTERN.fullmatch(identifier) or not raw_path:
                    continue
                path = Path(raw_path)
                if path.suffix == '.jsonl' and path.stem[-36:] == identifier and not path.is_symlink():
                    try:
                        path = resolved_session_path(path)
                    except (OSError, RuntimeError, ValueError):
                        continue
                    if path.is_relative_to(allowed):
                        result.append(path)
            return tuple(result)
        except (OSError, sqlite3.Error, ValueError):
            continue
    return ()


def is_desktop_session(session):
    return desktop_launch_source(session.originator, session.source)


def desktop_launch_source(originator, source):
    # Exec workers can inherit the Desktop launch label. Their actual executor
    # role wins over that label; legacy Desktop headers still use vscode/cli.
    return (source != 'exec' and isinstance(originator, str)
            and originator.casefold().startswith('codex desktop'))


def is_subagent_session(session):
    # A fork has ancestry but is an independent chat. Agent ownership needs an
    # explicit native source or an agent path, not merely forked_from_id.
    return (session.source == 'subagent' or getattr(session, 'thread_source', '') == 'subagent'
            or bool(session.parent_id and getattr(session, 'agent_path', '')))


@lru_cache(maxsize=128)
def cold_desktop_questions(path, fingerprint):
    """Read recent question events without indexing the transcript first."""
    try:
        with path.open('rb') as stream:
            stat = os.fstat(stream.fileno())
            if (stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns) != fingerprint:
                return ()
            line = stream.readline(MAX_LINE + 1)
        if len(line) > MAX_LINE or not line.endswith(b'\n'):
            return ()
        header = json.loads(line)
        if not isinstance(header, dict) or header.get('type') != 'session_meta':
            return ()
        session = Session(path, stat)
        session.consume(header)
        if not is_desktop_session(session) or is_subagent_session(session):
            return ()
        start = max(len(line), stat.st_size - 1024 * 1024)
        if session.recover_desktop_questions(start, stat.st_size, discard_first=start > len(line)):
            return tuple(session.async_questions.values())
    except (OSError, ValueError, RecursionError):
        pass
    return ()


def use_desktop_name(item, metadata):
    if metadata.get('name'):
        item['title'] = metadata['name']
    return item


class Monitor:
    def __init__(self):
        self.lock = threading.Lock()
        self.files = {}
        self.selected_agent_paths = OrderedDict()
        self.selected_agent_lock = threading.Lock()
        self.parse_lock = threading.Lock()
        self.selection_event = threading.Event()
        self.selection_worker = None
        self.selection_target = None
        self.source_title_cache = OrderedDict()
        self.source_title_lock = threading.Lock()
        self.session_cache = SessionCache()
        self.snapshot = LogSnapshot()
        self.requests = []
        # Everything derived from self.requests is memoised per published version:
        # requests change only when logs() republishes (every ~3 s), polls are far more frequent.
        self.requests_version = 0
        self._derived, self._derived_version = {}, -1
        self.latest_requests = {}
        self.log_updated = 0
        self.last_scan = 0
        self.scan_window = None
        self.warnings = []
        self.log_warning = ""
        self.lock_ids = None
        self.speed_stats = {}
        self.log_cache, self.log_labels, self.log_max_ms = {}, None, 0
        self.speed_as_of = 0
        self.discovered = False
        self.stop_event = threading.Event()
        self.worker = None
        self.header_stats = {key: counters([]) for key in ("1h", "24h")}
        self.metrics_ready = False
        self.quota_usage = QuotaUsage(DATA_FOLDER / 'quota_history.sqlite')

    def ensure_selected_session(self, thread_id):
        """Load only an explicitly selected native agent, bounded and read-only."""
        if not isinstance(thread_id, str) or not ID_PATTERN.fullmatch(thread_id):
            return False
        with self.lock:
            existing = next((value for value in self.files.values() if value.id == thread_id), None)
        metadata = AGENT_THREADS.metadata(thread_id)
        if metadata and not metadata.get('is_agent') and (desktop_launch_source(metadata.get('originator'),metadata.get('source'))
                or existing and is_desktop_session(existing)):
            return self._select_desktop(thread_id,metadata,existing)
        if not metadata or not metadata.get('is_agent'):
            return existing is not None
        value = metadata.get('rollout_path')
        if not isinstance(value, str) or not value:
            return existing is not None
        path = Path(value)
        try:
            allowed = (resolved_session_path(SESSION_ROOT), resolved_session_path(SESSION_ROOT.parent / 'archived_sessions'))
            if (path.is_symlink() or path.suffix != '.jsonl' or path.stem[-36:] != thread_id
                    or not any(resolved_session_path(path).is_relative_to(root) for root in allowed)):
                return False
            stat = path.stat()
            with path.open('rb') as stream:
                first = stream.readline(MAX_LINE + 1)
            if len(first) > MAX_LINE or not first.endswith(b'\n'):
                return False
            header = json.loads(first)
            if (header.get('type') != 'session_meta' or not isinstance(header.get('payload'), dict)
                    or header['payload'].get('id') != thread_id):
                return False
        except (OSError, ValueError, TypeError, AttributeError):
            return False
        # Serialize only selected-agent disk projection, never the global request
        # lock. Background parsing is still free to catch this retained path up.
        guard = getattr(self, 'selected_agent_lock', None)
        if guard is None:
            self.selected_agent_lock = guard = threading.Lock()
        with guard,self.parse_lock:
            with self.lock:
                cached = self.files.get(path)
            deadline = time.perf_counter() + .1
            session = cached.snapshot() if cached else self.session_cache.load(path, stat) or Session(path, stat)
            if not session.caught_up or session.offset != stat.st_size or session.mtime != stat.st_mtime:
                session.read(stat, deadline)
            published = session.snapshot()
            with self.lock:
                current = self.files.get(path)
                if not current or current.identity != published.identity or current.offset <= published.offset:
                    self.files[path] = published
                retained = getattr(self, 'selected_agent_paths', OrderedDict())
                now = time.time()
                retained = OrderedDict((key, expires) for key, expires in retained.items() if expires > now)
                retained.pop(path, None)
                retained[path] = now + 300
                while len(retained) > 8:
                    retained.popitem(last=False)
                self.selected_agent_paths = retained
            return True

    def _select_desktop(self, thread_id, metadata, existing):
        """Register foreground demand; never parse a full rollout on the HTTP thread."""
        try:
            path=Path(metadata.get('rollout_path') or '')
            allowed=(resolved_session_path(SESSION_ROOT),resolved_session_path(SESSION_ROOT.parent/'archived_sessions'))
            if (path.is_symlink() or path.suffix!='.jsonl' or path.stem[-36:]!=thread_id
                    or not any(resolved_session_path(path).is_relative_to(root) for root in allowed)):
                return False
            stat=path.stat()
            with path.open('rb') as source:
                raw=source.readline(MAX_LINE+1)
            header=json.loads(raw) if len(raw)<=MAX_LINE and raw.endswith(b'\n') else None
            if (not isinstance(header,dict) or header.get('type')!='session_meta'
                    or not isinstance(header.get('payload'),dict) or header['payload'].get('id')!=thread_id):
                return False
            now=time.time()
            with self.lock:
                if existing is None:
                    placeholder=Session(path,stat)
                    placeholder.consume(header)
                    self.files[path]=placeholder
                retained=OrderedDict((p,end) for p,end in self.selected_agent_paths.items() if end>now)
                retained.pop(path,None);retained[path]=now+300
                while len(retained)>8:retained.popitem(last=False)
                self.selected_agent_paths=retained
                self.selection_target=(thread_id,path,now+300)
            self.start()
            self.selection_event.set()
            return True
        except (OSError,ValueError,TypeError,AttributeError):
            return existing is not None

    def _selection_background(self):
        """Foreground indexing is independent of slow quota SQL and bulk discovery."""
        while not self.stop_event.is_set():
            self.selection_event.wait(.5);self.selection_event.clear()
            with self.lock:target=self.selection_target
            if not target or target[2]<time.time():continue
            thread_id,source_path,_=target
            try:
                path=FORK_HISTORY.project(source_path);stat=path.stat()
                with self.parse_lock:
                    stat=path.stat()
                    with self.lock:cached=self.files.get(path)
                    session=cached.snapshot() if cached else self.session_cache.load(path,stat) or Session(path,stat)
                    if not session.caught_up or session.offset!=stat.st_size or session.mtime!=stat.st_mtime:
                        session.read(stat,time.perf_counter()+.25)
                        self.session_cache.save(session,stat)
                    published=session.snapshot()
                    with self.lock:
                        current=self.files.get(path)
                        if not current or current.identity!=published.identity or current.offset<=published.offset:
                            self.files[path]=published
                        if path!=source_path:self.files.pop(source_path,None)
                if not published.caught_up and not published.waiting_for_record_end:
                    self.selection_event.set()
            except (OSError,ValueError,TypeError,sqlite3.Error) as error:
                with self.lock:
                    self.warnings=['Chưa cập nhật lịch sử '+thread_id+': '+safe_text(str(error),200)]
                # Retain the last valid display projection; a transient source
                # race never deletes it or replaces it with delta-only history.

    def start(self):
        with self.lock:
            if self.worker is None:
                self.worker = threading.Thread(target=self._background, name="rollout-loader", daemon=True)
                self.worker.start()
            if self.selection_worker is None:
                self.selection_worker=threading.Thread(target=self._selection_background,name='selected-rollout-loader',daemon=True)
                self.selection_worker.start()

    def stop(self):
        self.stop_event.set()
        self.selection_event.set()
        if self.worker:
            self.worker.join(timeout=5)
        if self.selection_worker:
            self.selection_worker.join(timeout=5)

    def _background(self):
        while not self.stop_event.is_set():
            try:
                self.refresh("2d", full=True)
                self.quota_usage.refresh(_EMAILS["details"], _EMAILS["meta_at"])
            except Exception as exc:
                with self.lock:
                    self.warnings = ["Lỗi đọc lịch sử: " + safe_text(str(exc), 200)]
            self.stop_event.wait(1)

    def logs(self, now):
        if now - self.log_updated < 3:
            return
        try:
            emails = account_emails(now)
            with self.snapshot.connection() as conn:
                if not self.metrics_ready:
                    # Publish aggregate metrics before projecting 20+ fields for all
                    # 2-day requests. No request handler waits for either SQL query.
                    metrics = conn.execute(HEADER_QUERY, (int((now - 86400) * 1000),
                                           *([int((now - 3600) * 1000)] * 3))).fetchone()
                    with self.lock:
                        self.header_stats = {period: {field: numeric(metrics[prefix + "_" + field])
                                                      for field in ("requests", "tokens", "errors")}
                                             for period, prefix in (("1h", "h"), ("24h", "d"))}
                        self.metrics_ready = True
                speed_rows = []
                # Provider output includes reasoning. This interval starts at the
                # first protocol event, not necessarily the first visible token.
                # Only recent completed successes can supply a displayed rate.
                for speed in conn.execute(
                        "SELECT account_id, timestamp, success, http_status, error_category, output_tokens, "
                        "output_generation_ms, service_tier, requested_service_tier "
                        "FROM request_logs WHERE timestamp >= ? AND timestamp <= ? ORDER BY timestamp DESC, id DESC",
                        (int((now - RECENT_SECONDS) * 1000), int(now * 1000))):
                    key = "id:" + str(speed["account_id"]) if speed["account_id"] in emails else REMOVED_KEY
                    speed_rows.append({'account_key': key, 'timestamp': numeric(speed['timestamp']) / 1000,
                                       'success': speed['success'], 'http_status': speed['http_status'],
                                       'error_category': speed['error_category'],
                                       'output_tokens': speed['output_tokens'], 'duration_ms': speed['output_generation_ms'],
                                       'tier': speed['requested_service_tier'] or speed['service_tier']})
                speeds = summarize_speeds(speed_rows, now)
                # The oldest selectable window is yesterday at local midnight.
                since_ms = int(min(cutoff("2d", now), now - 86400) * 1000)
                # Quota/auth timestamps change independently of account identity.
                # Comparing the entire details export used to invalidate all
                # historical request rows on every metadata refresh.
                labels = (dict(emails), {key: detail.get('title') for key, detail in _EMAILS['details'].items()},
                          dict(_EMAILS['by_email']))
                cache = self.log_cache
                if labels != self.log_labels or not cache:
                    cache, query_from = {}, since_ms
                else:
                    # Incremental: re-read only recent rows (overlap catches late updates).
                    query_from = max(since_ms, self.log_max_ms - LOG_OVERLAP_MS)
                for row in conn.execute(LOG_QUERY, (query_from,)):
                    cache[str(row["log_id"])] = project_log(row, emails)
                for key in [k for k, r in cache.items() if r["_ms"] < since_ms]:
                    del cache[key]
                self.log_cache, self.log_labels = cache, labels
                self.log_max_ms = max((r["_ms"] for r in cache.values()), default=since_ms)
                result = sorted(cache.values(), key=lambda r: (r["_ms"], r["_order"]), reverse=True)
                latest = {}
                for row in result:
                    latest.setdefault(row["thread_id"], row)
                with self.lock:
                    self.requests, self.latest_requests = result, latest
                    self.requests_version += 1
                    self.speed_stats, self.speed_as_of = speeds, now
                    self.log_warning = ""
        except (sqlite3.Error, OSError) as exc:
            self.log_warning = "Chưa cập nhật được Cockdex: " + safe_text(str(exc), 200)
        self.log_updated = now

    def refresh(self, window, full=False, focus=None):
        now = time.time()
        # Names only: never open, stat, lock, or modify a writer's lock file.
        try:
            self.lock_ids = {name[:-5] for name in os.listdir(LOCK_ROOT)
                             if not name.startswith(".") and name.endswith(".lock")
                             and ID_PATTERN.fullmatch(name[:-5])}
        except OSError:
            self.lock_ids = None
        self.warnings = []
        begin = datetime.fromtimestamp(cutoff(window, now)).date()
        end = datetime.fromtimestamp(now).date()
        paths = set(active_desktop_rollouts(SESSION_ROOT, int(cutoff(window, now)), int(now // 5)))
        with self.lock:
            self.selected_agent_paths = OrderedDict((path, expires) for path, expires in getattr(self, 'selected_agent_paths', {}).items() if expires > now)
            paths.update(self.selected_agent_paths)
        candidates = []
        day = begin
        while day <= end:
            folder = SESSION_ROOT / day.strftime("%Y/%m/%d")
            try:
                # Deliberately non-recursive. Never enumerate the sessions root.
                for path in folder.glob("rollout-*.jsonl"):
                    if path.is_symlink() or not ID_PATTERN.fullmatch(path.stem[-36:]):
                        continue
                    paths.add(path)
            except OSError:
                self.warnings.append("Không đọc được thư mục " + day.isoformat())
            day += timedelta(days=1)
        projected_paths = set()
        projection_waiting = set()
        for path in paths:
            try:
                projected_paths.add(FORK_HISTORY.project(path))
            except (OSError, ValueError, TypeError, sqlite3.Error) as error:
                try:
                    path.stat()
                except FileNotFoundError:
                    # A cached SQL/foreground lookup can still name a rollout
                    # that Desktop moved. Do not resurrect its cached loading
                    # placeholder. Missing fork dependencies are different:
                    # an existing source may retain its last valid projection.
                    with self.lock:
                        self.files.pop(path, None)
                        self.selected_agent_paths.pop(path, None)
                    continue
                except OSError:
                    pass  # Permission/read errors remain visible below.
                self.warnings.append('Chưa đọc đủ lịch sử ' + path.stem[-36:] + ': ' + safe_text(str(error), 200))
                prior=FORK_HISTORY.last_valid(path)
                if prior is not None:projected_paths.add(prior)
                else:
                    with self.lock:placeholder=self.files.get(path)
                    if placeholder is not None:
                        projected_paths.add(path);projection_waiting.add(path)
        paths = projected_paths
        for path in paths:
            if path in projection_waiting:continue  # Loading placeholder, never delta-only parsing.
            try:
                stat = path.stat()
                with self.lock:
                    session = self.files.get(path)
                if session is None:
                    # Disk reads and JSON decoding never hold the request lock.
                    session = self.session_cache.load(path, stat) or Session(path, stat)
                    with self.lock:
                        self.files[path] = session
                candidates.append((session, stat))
            except FileNotFoundError:
                # Desktop archive moves the rollout after discovery/SQL lookup.
                # A vanished path is ordinary lifecycle, not a failed file read.
                with self.lock:
                    self.files.pop(path, None)
                continue
            except OSError:
                self.warnings.append("Không đọc được phiên " + path.stem[-36:])
        # Bound the file cache to the selected date folders.
        with self.lock:
            self.files = {p: s for p, s in self.files.items() if p in paths}
            self.discovered = True
        # Files with unread bytes first (their mtime may be stale on Windows), then newest activity.
        candidates.sort(key=lambda pair: (pair[0].id in (self.lock_ids or set()), pair[0].id == focus,
                                          pair[1].st_size != pair[0].offset,
                                          max(pair[1].st_mtime, pair[0].last_event)), reverse=True)
        scan_deadline = time.perf_counter() + SCAN_BUDGET_SECONDS
        for cached, stat in candidates:
            if time.perf_counter() >= scan_deadline:
                break
            if (cached.caught_up and cached.offset == stat.st_size and cached.mtime == stat.st_mtime
                    and cached.identity == (stat.st_dev, stat.st_ino)):
                continue
            try:
                with self.parse_lock:
                    with self.lock:
                        latest=self.files.get(cached.path,cached)
                    stat=latest.path.stat()
                    session = latest.snapshot()
                    old_offset = session.offset
                    session.read(stat, min(scan_deadline, time.perf_counter() + CHUNK_SECONDS))
                    self.session_cache.save(session, stat)
                    published = session.snapshot()
                    status = published.summary(time.time(), self.lock_ids)['status']
                    if old_offset != session.offset or not published.feed_cache or published.feed_status != status:
                        published.feed_cache = None
                        published.feed_cache = {3: self.feed(published, 3)}
                        published.preview_cache = self.conversation_preview(published)
                        published.feed_status = status
                    with self.lock:
                        current = self.files.get(session.path)
                        if not current or current.identity != published.identity or current.offset <= published.offset:
                            self.files[session.path] = published
            except FileNotFoundError:
                with self.lock:
                    self.files.pop(cached.path, None)
            except OSError:
                self.warnings.append('Không đọc được phiên ' + cached.id)
        # Publish restored conversations before the first Cockpit SQL projection.
        # Sidebar/detail requests can use their index while quota loads separately.
        self.logs(now)
        self.last_scan, self.scan_window = now, window
        return now

    def derived(self, name, key, build):
        """Memoise a value computed from self.requests until logs() publishes a new version.
        Callers must treat the result as read-only."""
        if self._derived_version != self.requests_version:
            self._derived, self._derived_version = {}, self.requests_version
        slot = (name, key)
        if slot not in self._derived:
            self._derived[slot] = build()
        return self._derived[slot]

    def selected(self, window, now):
        since = cutoff(window, now)
        return self.derived("selected", since, lambda: [r for r in self.requests if r["timestamp"] >= since])

    def groups(self, window, now):
        def build():
            groups = {}
            for row in self.selected(window, now):
                groups.setdefault(row["thread_id"], []).append(row)
            return groups
        return self.derived("groups", cutoff(window, now), build)

    def header_counters(self, now):
        def build():
            recent = [r for r in self.requests if r["timestamp"] >= now - 86400]
            return {"1h": counters([r for r in recent if r["timestamp"] >= now - 3600]), "24h": counters(recent)}
        return self.derived("header", int(now // 10), build)

    def describe(self, session, rows, now, live=True):
        item = session.summary(now, self.lock_ids)
        # Request totals, labels and account history change only when logs republishes.
        def facts():
            result = counters(rows)
            result["accounts"] = sorted({r["account"] for r in rows})
            result["account_keys"] = sorted({r["account_key"] for r in rows})
            latest = self.latest_requests.get(session.id)
            result["current_account"] = latest["account"] if latest else ""
            result["current_account_key"] = latest["account_key"] if latest else ""
            labels = set(result["accounts"] + ([result["current_account"]] if result["current_account"] else []))
            result["account_titles"] = {label: _EMAILS["details"].get(key, {}).get("title", label)
                                      for key, label in _EMAILS["map"].items() if label in labels}
            if result["current_account"] and result["current_account"] not in result["accounts"]:
                result["accounts"].append(result["current_account"])
            return result
        item.update(self.derived("session_requests", session.id, facts))
        item['current_speed_tps'] = self.account_speed(item['current_account_key'], now)['speed_tps']
        item["model"] = item["model"] or (rows[0]["model"] if rows else "")
        item["last_activity"] = max(item["last_activity"], rows[0]["timestamp"] if rows else 0)
        item["local"] = True
        if live:
            item.update(session.live(item["status"]))
        return item

    def account_stats(self, now):
        """All known accounts, including idle summaries rows, from refreshed caches."""
        accounts = self.derived("accounts", int(now // 10), lambda: self._account_stats(now))
        return [dict(a) for a in accounts]

    def _account_stats(self, now):
        registered = {"id:" + str(k): safe_text(v, 250) for k, v in _EMAILS["map"].items()}
        rows_by_account = {key: [] for key in registered}
        for row in self.requests:
            rows_by_account.setdefault(row["account_key"], []).append(row)
        accounts = []
        latest_keys = [key for key, rows in rows_by_account.items() if rows]
        latest_sources = dict(zip(latest_keys, self.request_sources([rows_by_account[key][0] for key in latest_keys])))
        for key, rows in rows_by_account.items():
            account = registered.get(key) or REMOVED_LABEL
            last = rows[0]["timestamp"] if rows else 0
            errors = [rows[0]] if rows and rows[0]['error'] and 0 <= now - last <= RECENT_SECONDS else []
            meta = _EMAILS["details"].get(key.removeprefix("id:"), {})
            auth_error = meta.get("auth_error") is True and now - (meta.get("auth_checked_at") or 0) <= 1200
            state = "error" if errors or auth_error else "working" if last >= now - 120 else "idle"
            accounts.append({"key": key, "account": account, "last_request": last, "state": state,
                             **_EMAILS["details"].get(key.removeprefix("id:"), {}),
                             **self.account_speed(key, now),
                             'latest_request': latest_sources.get(key),
                             'request_recent': bool(last and 0 <= now - last <= RECENT_SECONDS),
                             "meta_at": _EMAILS["meta_at"],
                             "meta_stale": not _EMAILS["meta_at"] or now - _EMAILS["meta_at"] > 1200 or
                                           (bool(_EMAILS["details"].get(key.removeprefix("id:"), {}).get("usage_updated_at")) and
                                            now - numeric(_EMAILS["details"][key.removeprefix("id:")]["usage_updated_at"]) > 1200),
                             "error_message": "Cần đăng nhập lại (HTTP 401)" if auth_error else (errors[0]["error_message"] or
                                               "Yêu cầu thất bại (HTTP " + errors[0].get("http_status", "?") + ")") if errors else "",
                             "registered": key in registered,
                             "stats": {"1h": counters([r for r in rows if r["timestamp"] >= now - 3600]),
                                       "24h": counters([r for r in rows if r["timestamp"] >= now - 86400])}})
        return sorted(accounts, key=lambda a: a["last_request"], reverse=True)

    def account_speed(self, key, now):
        metadata = _EMAILS['details'].get(key.removeprefix('id:'), {})
        return visible_speed(self.speed_stats.get(key), metadata, now)

    def request_sources(self, rows):
        """Fresh bounded identity metadata, without changing cached request facts."""
        ids = tuple(sorted({row.get('thread_id') for row in rows
                            if isinstance(row.get('thread_id'), str) and ID_PATTERN.fullmatch(row['thread_id'])}))
        if not ids:
            return [{**{k: copy.deepcopy(v) for k, v in row.items() if not k.startswith('_')},
                     'thread_title': 'Chưa rõ chat', 'thread_source': 'unknown', 'thread_parent_title': ''} for row in rows]
        titles = desktop_catalog(SESSION_ROOT.parent, ids, int(time.time() // 3))
        local = {session.id: session.title for session in getattr(self, 'files', {}).copy().values() if session.id in ids}
        metadata = AGENT_THREADS.metadata_many(ids)
        parents = AGENT_THREADS.metadata_many(meta['parent_id'] for meta in metadata.values() if meta.get('parent_id'))
        sources = {}
        for identifier in ids:
            meta = metadata.get(identifier, {})
            agent = meta.get('is_agent') is True
            title = ((meta.get('native_name') or meta.get('title') or meta.get('name')) if agent else
                     titles.get(identifier, {}).get('name') or meta.get('title') or local.get(identifier))
            parent = parents.get(meta.get('parent_id')) if agent else None
            sources[identifier] = {'thread_title': safe_text(title or 'Chat ' + identifier[:8], 400),
                                   'thread_source': 'subagent' if agent else 'exec' if meta.get('source') == 'exec' else
                                                    'desktop' if meta.get('source') == 'vscode' else 'unknown',
                                   'thread_parent_title': safe_text((parent or {}).get('title'), 400)}
        return [{**{k: copy.deepcopy(v) for k, v in row.items() if not k.startswith('_')},
                 **sources.get(row.get('thread_id'), {'thread_title': 'Chưa rõ chat', 'thread_source': 'unknown',
                                                      'thread_parent_title': ''})} for row in rows]

    @staticmethod
    def _call_view(entry, output=None, running=False, turn_start=0, full=False, compact=False):
        keys = ("sequence", "name", "call_id", "timestamp", "preview", "action", "icon", "target",
                "patch_added", "patch_removed", "patch_files", "command_count", "status", "exit_code")
        call = {key: entry[key] for key in keys if key in entry}
        pending = not entry.get("done") and running and entry["timestamp"] >= turn_start
        call.update(kind="activity", pending=pending, done=bool(entry.get("done")),
                    failed=bool(entry.get("failed") or entry.get("exit_code")), duration=entry.get("duration"))
        if output is not None and call["duration"] is None:
            call["duration"] = max(0, output["timestamp"] - entry["timestamp"])
        if not call["done"] and not pending:
            call.update(interrupted=True)
        # Tool bodies are fetched on explicit expansion. Previously one response
        # encoded them in history_entries, group.calls and group.items, although
        # the corresponding rows were collapsed.
        if not full:
            call['lazy'] = True
        if full and not compact:
            call["text"] = entry.get("text", "")
            call['presentation'] = tool_presentation(entry.get('name', ''), entry.get('text', ''))
            call['call_image_count'] = output.get('image_count', 0) if output else 0
            if output:
                call['call_image_entry'] = output['sequence']
        if output is not None and full and not compact:
            value = output.get("text", "")
            lines = value.splitlines(keepends=True)
            shown = value if full else "".join(lines[:200])[:32000]
            call.update(output=shown, output_more=len(shown) < len(value), output_lines=len(lines))
        return call

    @staticmethod
    def history_entry(entry, history_version=None):
        if entry['kind'] not in {'tool_call', 'tool_output'}:
            return {**entry, 'history_version': history_version} if entry.get('text_more') else entry
        # Keep sequence, pairing and tool state; never truncate the stored source.
        # full_call re-reads the original indexed lines when the user expands it.
        return {**{key: value for key, value in entry.items() if key != 'text'}, 'lazy': True}

    def enrich_source_titles(self, entries):
        """Resolve transport chat names in one indexed batch, never author identity.

        Presentation-only metadata is refreshed independently from transcript and
        feed checkpoints, so renames do not require rereading a large rollout.
        """
        from bridge_provenance import BridgeProvenance, verified_display_text
        if not hasattr(self,'bridge_provenance'):
            self.bridge_provenance=BridgeProvenance()
        projected=[]
        native_links = NativeAgentLinks(AGENT_THREADS)
        for entry in entries:
            entry = native_links.enrich(entry)
            author_fields={'author_app','author_id','author_title','author_provenance','bridge_message_id','bridge_message_sha256','display_text'}
            raw={key:value for key,value in entry.items() if key not in author_fields} if author_fields.intersection(entry) else entry
            claim=self.bridge_provenance.lookup(raw)
            if claim:
                display=verified_display_text(raw,claim)
                projected.append({**raw,**claim,**({'display_text':display} if display is not None else {})})
            else:projected.append(raw)
        entries=projected
        identifiers = {entry.get('source_thread_id') for entry in entries
                       if entry.get('kind') == 'collaborator' and entry.get('message_source') != 'cockdex_worker'
                       and isinstance(entry.get('source_thread_id'), str)
                       and ID_PATTERN.fullmatch(entry['source_thread_id'])}
        identifiers.update(entry['author_id'] for entry in entries if entry.get('author_app')=='codex'
                           and isinstance(entry.get('author_id'),str) and ID_PATTERN.fullmatch(entry['author_id']))
        identifiers.update(entry['target_thread_id'] for entry in entries
                           if isinstance(entry.get('target_thread_id'), str) and ID_PATTERN.fullmatch(entry['target_thread_id']))
        if not identifiers:
            return entries
        if not hasattr(self, 'source_title_lock'):
            self.source_title_lock, self.source_title_cache = threading.Lock(), OrderedDict()
        now = time.monotonic()
        root = SESSION_ROOT.parent
        with self.source_title_lock:
            titles = {identifier: self.source_title_cache.get((str(root), identifier), (now, identifier[:8]))[1]
                      for identifier in identifiers}
            missing = sorted(identifier for identifier in identifiers
                             if (str(root), identifier) not in self.source_title_cache
                             or now - self.source_title_cache[(str(root), identifier)][0] >= 3)
            if missing:
                # The catalog uses exact IDs and bounded SQL IN batches. A
                # negative lookup is cached too; there is no per-message query.
                names = desktop_catalog(root, tuple(missing), int(time.time() // 3))
                known = {session.id: session for session in self.files.copy().values() if session.id in identifiers}
                for identifier in missing:
                    title = names.get(identifier, {}).get('name')
                    if not title:
                        session = known.get(identifier)
                        if session is not None and getattr(session, 'originator', ''):
                            try:
                                if session.path.is_file():
                                    title = session.title
                            except (OSError, AttributeError):
                                pass
                    title = safe_text(title, 400).strip() if isinstance(title, str) else ''
                    titles[identifier] = title or identifier[:8]
                    key = (str(root), identifier)
                    self.source_title_cache[key] = (now, titles[identifier])
                    self.source_title_cache.move_to_end(key)
                while len(self.source_title_cache) > 4096:
                    self.source_title_cache.popitem(last=False)
        result=[]
        for entry in entries:
            extra={}
            if entry.get('kind')=='collaborator' and entry.get('message_source')!='cockdex_worker':
                if isinstance(entry.get('source_thread_id'),str) and entry['source_thread_id'] in titles:
                    extra['source_title']=titles[entry['source_thread_id']]
                if entry.get('author_app')=='codex' and entry.get('author_id') in titles:
                    extra['author_title']=titles[entry['author_id']]
                if entry.get('target_thread_id') in titles:
                    extra['target_title']=titles[entry['target_thread_id']]
            named = {**entry,**extra} if extra else entry
            result.append(native_links.display_names(named, titles))
        return result

    def rendered_units(self, session, limit=None, now=None, include_live=True, full=False, compact=False, raw_limit=None, enrich_sources=True):
        """One public transcript model for both card and detail components."""
        if not session:
            return []
        now = time.time() if now is None else now
        status = session.summary(now, self.lock_ids)["status"]
        running = status == "running"
        raw = list(session.timeline)  # Rollout sequence, including equal timestamp entries.
        if raw_limit is not None:
            raw = raw[-raw_limit:]
        outputs = {e["call_id"]: e for e in raw if e["kind"] == "tool_output" and e.get("call_id")}
        paired = {e.get("call_id") for e in raw if e["kind"] == "tool_call"}
        units, activity, previous_ts = [], [], None

        def flush():
            if not activity:
                return
            calls = [a for a in activity if a["kind"] == "activity"]
            thoughts = [a for a in activity if a["kind"] == "reasoning"]
            thought_duration = sum(t.get("duration", 0) for t in thoughts)
            if not calls:
                units.append({**thoughts[0], "text": "\n\n".join(t["text"] for t in thoughts if t.get("text")),
                              "thought_count": len(thoughts),
                              "duration": thought_duration if thought_duration >= 0.5 else None})
                activity.clear()
                return
            files = set(path for call in calls for path in call.get("patch_files", []))
            commands = sum(call.get("command_count", 0) for call in calls)
            failed = sum(bool(call.get("failed") or call.get("interrupted")) for call in calls)
            pending = [call for call in calls if call.get("pending")]
            units.append({"kind": "group", "sequence": activity[0]["sequence"],
                          "call_id": calls[0].get("call_id", ""), "timestamp": activity[0]["timestamp"],
                          "calls": list(calls), "count": len(calls), "command_count": commands,
                          "items": [a for a in activity if a["kind"] != "reasoning" or a.get("text", "").strip()],
                          "thought_count": len(thoughts), "thought_duration": thought_duration,
                          "file_count": len(files), "failed_count": failed, "pending_count": len(pending),
                          "active_index": next((i + 1 for i, c in enumerate(calls) if c.get("pending")), 0),
                          "since": pending[0]["timestamp"] if pending else None})
            activity.clear()

        for entry in raw:
            kind, ts = entry["kind"], entry["timestamp"]
            neighbour_ts = previous_ts
            if kind == "tool_output":
                previous_ts = ts
                if entry.get("call_id") in paired:
                    continue
                # Orphan results never become raw output prose in a conversation.
                orphan = {**entry, "kind": "tool_call", "done": True, "preview": "Kết quả công cụ",
                          "target": "", "action": "result", "text": "", "icon": "↳"}
                activity.append(self._call_view(orphan, entry, full=full, compact=compact))
                continue
            if kind in {"user", "assistant", "collaborator"} and previous_ts is not None and ts - previous_ts > 300:
                flush()
                units.append({"kind": "turn_boundary", "timestamp": ts, "sequence": entry["sequence"]})
            previous_ts = ts
            if kind == "tool_call":
                output = outputs.get(entry.get("call_id"))
                if output:
                    entry = {**entry, **{key: output.get(key) for key in ("status", "exit_code", "duration", "failed")}, "done": True}
                activity.append(self._call_view(entry, output, running, session.turn_start, full, compact))
                continue
            unit = {key: entry[key] for key in ("kind", "text", "timestamp", "sequence")}
            if kind == 'error':
                unit.update({key: entry[key] for key in ('code', 'turn_id') if key in entry})
            if entry.get('automation'):
                unit['automation'] = entry['automation']
            if kind == 'collaborator':
                unit.update({key: entry[key] for key in COLLABORATOR_FIELDS if key in entry})
            if entry.get('text_more'):
                unit.update(text_more=True, history_version=session.history_version)
            if entry.get('image_count'):
                unit['image_count'] = entry['image_count']
            if entry.get('question_replies'):
                unit['question_replies'] = entry['question_replies']
            if kind == "reasoning":
                # Summary records are emitted at completion; the previous item bounds elapsed thought.
                if neighbour_ts is not None and ts >= neighbour_ts:
                    unit["duration"] = ts - neighbour_ts
                # Keep the whole work burst together. Thought text renders inline
                # inside this group rather than introducing another nested fold.
                activity.append(unit)
                continue
            flush()
            units.append(unit)
        flush()
        if limit is not None:
            units = units[-limit:]
        if include_live and status in {"running", "idle"}:
            live = session.live(status)
            pending = live["pending_call"]
            units.append({"kind": "live", "mode": "idle" if status == "idle" else "tool" if pending else "thinking",
                          "timestamp": now, "since": pending["timestamp"] if pending else live["drafting_since"],
                          "pending_call": pending, "pending_count": len(live["pending_calls"])})
        return self.enrich_source_titles(units) if enrich_sources else units

    def feed(self, session, limit=1, live=False):
        if session and getattr(session, "feed_cache", None) and limit in session.feed_cache:
            units = list(session.feed_cache[limit])
            if live:
                status = session.summary(time.time(), self.lock_ids)["status"]
                if status in {"running", "idle"}:
                    current = session.live(status)
                    pending = current["pending_call"]
                    units.append({"kind": "live", "mode": "idle" if status == "idle" else "tool" if pending else "thinking",
                                  "timestamp": time.time(), "since": pending["timestamp"] if pending else current["drafting_since"],
                                  "pending_call": pending, "pending_count": len(current["pending_calls"])})
            return units
        units = self.rendered_units(session, limit, include_live=live, compact=True, enrich_sources=False)
        for unit in units:
            if "text" in unit:
                if unit['kind'] in {'user', 'assistant', 'collaborator'} and len(unit['text']) > (1800 if live else 240):
                    unit.update(text_more=True, history_version=session.history_version)
                unit["text"] = safe_text(unit["text"], 1800 if live else 240)
            if unit["kind"] != "group":
                continue
            # State carries a bounded recent summary. Expanding a group loads details on demand.
            if not live or unit["count"] > 1:
                if unit["count"] == 1 and not unit.get("thought_count"):
                    call = unit["calls"][0]
                    unit.update(exit_code=call.get("exit_code", 0), duration=call.get("duration"))
                    verbs = {"run": "chạy", "edit": "sửa", "create": "tạo", "delete": "xoá",
                             "image": "xem ảnh", "process": "đọc tiến trình", "web": "tìm web",
                             "wait": "chờ", "tool": "dùng công cụ", "result": "nhận kết quả"}
                    unit["label"] = ("Đang " if call["pending"] else "Đã ") + verbs.get(call.get("action"), "chạy")
                    if call.get("target"):
                        unit["label"] += " " + safe_text(call["target"], 180)
                    if call.get("patch_added") or call.get("patch_removed"):
                        unit["label"] += " +%d −%d" % (call.get("patch_added", 0), call.get("patch_removed", 0))
                unit.pop("calls", None)
                unit.pop("items", None)
                unit["lazy"] = True
            for call in unit.get("calls", []):
                call.pop("text", None)
                call.pop("output", None)
                call.pop("patch_files", None)
                call["lazy"] = True
        return units

    @staticmethod
    def conversation_preview(session):
        """A bounded plain conversation tail, independent of tools/full history."""
        if not session:
            return []
        result = []
        for entry in reversed(session.conversation_tail or session.timeline):
            if entry['kind'] not in {'user', 'assistant', 'collaborator'}:
                continue
            result.append({key: safe_text(entry[key], 640) if key == 'text' else entry[key]
                           for key in ('kind', 'text', 'timestamp', 'sequence')})
            if entry.get('text_more') or len(entry.get('text', '')) > 640:
                result[-1].update(text_more=True, history_version=session.history_version)
            if entry.get('image_count'):
                result[-1]['image_count'] = entry['image_count']
            if entry.get('question_replies'):
                result[-1]['question_replies'] = entry['question_replies']
            if entry.get('automation'):
                result[-1]['automation'] = entry['automation']
            if entry['kind'] == 'collaborator':
                result[-1].update({key: entry[key] for key in (*COLLABORATOR_FIELDS, 'source_title') if key in entry})
                source = entry.get('source_thread_id')
                if entry.get('message_source') != 'cockdex_worker' and isinstance(source, str) and ID_PATTERN.fullmatch(source):
                    result[-1].setdefault('source_title', source[:8])
            if len(result) == 2:
                break
        return list(reversed(result))

    def wall(self, window, show_all=False, ids=None):
        return self.state(window, "", False, wall_view=True, show_all=show_all, ids=ids)

    def history_page(self, session_id, before=None):
        self.ensure_selected_session(session_id)
        with self.lock:
            session = next((s for s in self.files.values() if s.id == session_id), None)
        if session is None:
            return None
        # The snapshot is immutable apart from its append-only offset index. File
        # reads and reconstruction happen outside the shared request lock.
        stat = session.path.stat()
        if ((stat.st_dev, stat.st_ino) != session.identity or stat.st_size < session.offset or
                (stat.st_size == session.offset and stat.st_mtime != session.mtime)):
            return {"reset": True, "entries": [], "before": 0, "end": 0}
        replay, start, end = session.history(before)
        return {"entries": self.enrich_source_titles([self.history_entry(e, session.history_version) for e in replay.timeline if e["sequence"] > start]),
                "before": start, "end": end, "has_older": start > 0,
                "entries_seen": session.entries_seen, "tool_count": session.tool_count,
                "history_version": session.history_version}

    def _search_projection_context(self):
        """Only proof-verified display text; no title/ancestry graph work."""
        root = getattr(self, 'search_proof_root', Path.home()/'.cockdex/bridge-provenance/v1')
        generation = bridge_proof_generation(root)
        reader = BridgeProvenance(root)
        author_fields = {'author_app','author_id','author_title','author_provenance',
                         'bridge_message_id','bridge_message_sha256','display_text'}
        def project(entries):
            projected = []
            for entry in entries:
                raw = {key:value for key,value in entry.items() if key not in author_fields}
                claim = reader.lookup(raw) if raw.get('kind') == 'collaborator' else None
                display = verified_display_text(raw, claim) if claim else None
                projected.append({**raw, **(claim or {}), **({'display_text':display} if display is not None else {})})
            return projected
        return generation, project, lambda: bridge_proof_generation(root) == generation

    def chat_search(self, session_id, query, offset=0, limit=30, through=None, cancelled=None):
        self.ensure_selected_session(session_id)
        with self.lock:
            session = next((s for s in self.files.values() if s.id == session_id), None)
            if not hasattr(self, '_chat_search_index'):
                self._chat_search_index = VisibleSearchIndex()
            index = self._chat_search_index
        if session is None:
            return None
        def admitted_session():
            # Snapshot only after the bounded index CPU slot admits this query.
            # Cancelled/rejected waiters must not allocate full offset copies.
            with self.lock:
                current = next((s for s in self.files.values() if s.id == session_id), None)
                if current is None:
                    raise ControlError('Phiên chat không còn trong nguồn lịch sử.', 404)
                frozen = copy.copy(current)
                frozen.entry_offsets = current.entry_offsets[:current.entries_seen]
                frozen.native_send_links = dict(current.native_send_links)
                frozen.history_sources = tuple(current.history_sources)
                return frozen
        try:
            return {'id': session_id, **index.search(None, query, offset, limit, through=through,
                text_limit=MAX_LINE, projection_context=self._search_projection_context,
                session_context=admitted_session, cancelled=cancelled, oversized='uncached')}
        except SearchIndexError as error:
            messages = {499:'Lượt tìm kiếm này đã được thay bằng yêu cầu mới.',
                        429:'Đang có nhiều lượt tìm kiếm. Chờ một chút rồi thử lại.',
                        413:'Hội thoại vượt giới hạn bộ nhớ tìm kiếm. Chưa trả kết quả một phần.'}
            raise ControlError(messages.get(error.status,
                'Nguồn lịch sử hoặc xác minh tin nhắn đã thay đổi. Tìm lại trong chat.'), error.status) from error
        except OSError as error:
            raise ControlError('Nguồn tìm kiếm đang thay đổi hoặc chưa đọc được. Thử lại.', 409) from error

    def chat_search_context(self, session_id, sequence, history_version):
        self.ensure_selected_session(session_id)
        with self.lock:
            session = next((s for s in self.files.values() if s.id == session_id), None)
        if session is None:
            return None
        if history_version != session.history_version:
            raise ControlError('Lịch sử đã thay đổi. Tìm lại trong chat.', 409)
        if not 1 <= sequence <= session.entries_seen:
            raise ValueError('Vị trí hội thoại không hợp lệ')
        replay, start, end = session.history(min(session.entries_seen, sequence + 20), count=41)
        return {'id': session_id, 'sequence': sequence,
                'entries': self.enrich_source_titles([self.history_entry(e, session.history_version)
                            for e in replay.timeline if e['sequence'] > start]),
                'before': start, 'end': end, 'entries_seen': session.entries_seen,
                'history_version': session.history_version}

    def chat_message(self, session_id, entry_number, history_version):
        """Expand only one indexed visible message; never expose analysis or tool records."""
        self.ensure_selected_session(session_id)
        with self.lock:
            session = next((s for s in self.files.values() if s.id == session_id), None)
        if not session:
            return None
        if history_version != session.history_version:
            raise ControlError('Lịch sử phiên đã thay đổi. Mở lại tin nhắn để tải đầy đủ.', 409)
        if not 1 <= entry_number <= min(session.entries_seen, len(session.entry_offsets)):
            return None
        with session.path.open('rb') as stream:
            stat = os.fstat(stream.fileno())
            if ((stat.st_dev, stat.st_ino) != session.identity or stat.st_size < session.offset
                    or (stat.st_size == session.offset and stat.st_mtime != session.mtime)):
                raise ControlError('Nguồn lịch sử đã thay đổi. Mở lại phiên để tải đầy đủ.', 409)
            position = session.entry_offsets[entry_number - 1]
            stream.seek(position)
            line = stream.readline(MAX_LINE + 1)
            source = read_user_image_record(stream, position) if len(line) > MAX_LINE and user_image_header(line) else None
        if source is None:
            if len(line) > MAX_LINE or not line.endswith(b'\n'):
                return None
            source = json.loads(line)
        if (not isinstance(source, dict) or not isinstance(source.get('payload'), dict)
                or source['payload'].get('channel') == 'analysis'):
            return None
        parser = Session(session.path, stat, text_limit=MAX_LINE)
        parser.native_send_links = session.native_send_links
        parser.history_sources = tuple(session.history_sources)
        parser.line_offset = position
        parser.consume(source)
        # A single abort/task-complete source record may emit several entries.
        ordinal = 0
        prior = entry_number - 2
        while prior >= 0 and session.entry_offsets[prior] == position:
            ordinal += 1
            prior -= 1
        entries = list(parser.timeline)
        if ordinal >= len(entries) or entries[ordinal]['kind'] not in {'user', 'assistant', 'collaborator'}:
            return None
        entry = entries[ordinal]
        message = {key: entry[key] for key in ('kind', 'text', 'image_count', 'question_replies',
            *COLLABORATOR_FIELDS, 'automation') if key in entry}
        # A one-line expansion cannot infer preceding requests. Reuse only an
        # exact indexed response association already observed in this session.
        previous = next((row for row in session.timeline if row['sequence'] == entry_number), None)
        if (previous and message.get('automation') and previous.get('automation', {}).get('source_digest') == message['automation']['source_digest']):
            message['automation'] = previous['automation']
        message.update(sequence=entry_number, history_version=session.history_version)
        return {'message': self.enrich_source_titles([message])[0]}

    def call_image(self, session_id, call_id, image_number):
        result = self.full_call(session_id, call_id, image_metadata=False)
        if not result:
            return None
        call = result['call']
        with self.lock:
            session = next((s for s in self.files.values() if s.id == session_id), None)
        images = self._call_image_parts(session, call.get('call_image_entry'), call.get('call_id'))
        if not 0 <= image_number < len(images):
            return None
        mime, encoded = images[image_number]
        if len(encoded) > (MAX_CALL_IMAGE_BYTES + 2) // 3 * 4:
            return None
        try:
            data = base64.b64decode(encoded, validate=True)
        except (ValueError, TypeError):
            return None
        return (mime, data) if len(data) <= MAX_CALL_IMAGE_BYTES and valid_image_signature(mime, data) else None

    @staticmethod
    def _call_image_parts(session, sequence, call_id):
        # Original tool output only. No argument, URL or local image path is read.
        if (not session or type(sequence) is not int or not 1 <= sequence <= len(session.entry_offsets)
                or not isinstance(call_id, str) or not call_id):
            return []
        with session.path.open('rb') as stream:
            info = os.fstat(stream.fileno())
            if ((info.st_dev, info.st_ino) != session.identity or info.st_size < session.offset
                    or info.st_size == session.offset and info.st_mtime != session.mtime):
                return []
            stream.seek(session.entry_offsets[sequence-1]);line = stream.readline(MAX_CALL_IMAGE_RECORD + 1)
        if len(line) > MAX_CALL_IMAGE_RECORD or not line.endswith(b'\n'):
            return []
        source = json.loads(line);payload = source.get('payload') if isinstance(source, dict) else None
        if (not isinstance(source, dict) or source.get('type') != 'response_item' or not isinstance(payload, dict)
                or payload.get('type') not in {'function_call_output', 'custom_tool_call_output'}
                or payload.get('call_id') != call_id):
            return []
        return message_images(payload.get('output'), max_images=None)

    def chat_image(self, session_id, entry_number, image_number):
        self.ensure_selected_session(session_id)
        with self.lock:
            session = next((s for s in self.files.values() if s.id == session_id), None)
        if (not session or not 1 <= entry_number <= session.entries_seen
                or entry_number > len(session.entry_offsets)):
            return None
        with session.path.open('rb') as stream:
            stat = os.fstat(stream.fileno())
            if (stat.st_dev, stat.st_ino) != session.identity or stat.st_size < session.offset:
                return None
            position = session.entry_offsets[entry_number - 1]
            stream.seek(position)
            line = stream.readline(MAX_LINE + 1)
            source = read_user_image_record(stream, position) if len(line) > MAX_LINE and user_image_header(line) else None
        if source is None:
            if len(line) > MAX_LINE or not line.endswith(b'\n'):
                return None
            source = json.loads(line)
        if not isinstance(source, dict):
            return None
        payload = source.get('payload')
        if (source.get('type') != 'response_item' or not isinstance(payload, dict)
                or payload.get('type') != 'message' or payload.get('role') != 'user'
                or payload.get('channel') == 'analysis'):
            return None
        images = message_images(payload.get('content'))
        if not 0 <= image_number < len(images):
            return None
        mime, encoded = images[image_number]
        data = base64.b64decode(encoded, validate=True)
        return (mime, data) if valid_image_signature(mime, data) else None

    def full_call(self, session_id, call_id, image_metadata=True):
        self.ensure_selected_session(session_id)
        with self.lock:
            session = next((s for s in self.files.values() if s.id == session_id), None)
        if session is None:
            return None
        before = session.entries_seen
        output = None
        # Only an explicitly expanded old call needs this bounded-memory search.
        while before > 0:
            replay, start, end = session.history(before)
            for entry in reversed(replay.timeline):
                if entry["kind"] == "tool_output" and (entry.get("call_id") or str(entry["sequence"])) == call_id:
                    output = entry
                if entry["kind"] != "tool_call" or (entry.get("call_id") or str(entry["sequence"])) != call_id:
                    continue
                if output:
                    entry = {**entry, **{key: output.get(key) for key in ("status", "exit_code", "duration", "failed")}, "done": True}
                call = self._call_view(entry, output, session.summary(time.time(), self.lock_ids)["status"] == "running",
                                       session.turn_start, full=True)
                if image_metadata and output:
                    call['call_image_count'] = len(self._call_image_parts(session, output['sequence'], call.get('call_id')))
                return {"call": call}
            before = start
        if output:
            orphan = {**output, 'kind': 'tool_call', 'done': True, 'preview': 'Kết quả công cụ',
                      'target': '', 'action': 'result', 'text': '', 'icon': '↳'}
            return {'call': self._call_view(orphan, output, full=True)}
        return None

    def desktop_questions(self, thread_id=None, verify=False):
        self.start()
        with self.lock:
            sessions = [s for s in self.files.values() if thread_id is None or s.id == thread_id]
        result = []
        for session in sessions:
            if not session.caught_up:
                if session.originator and (not is_desktop_session(session) or is_subagent_session(session)):
                    continue
                try:
                    stat = session.path.stat()
                    fingerprint = (stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns)
                    result.extend(cold_desktop_questions(session.path, fingerprint))
                except OSError:
                    pass
                continue
            if not session.async_questions or not is_desktop_session(session) or is_subagent_session(session):
                continue
            if verify:
                try:
                    stat = session.path.stat()
                    if ((stat.st_dev, stat.st_ino) != session.identity or not 0 <= stat.st_size - session.offset <= 512 * 1024
                            or stat.st_size == session.offset and stat.st_mtime != session.mtime):
                        continue
                    if stat.st_size > session.offset:
                        current = copy.copy(session)
                        current.async_questions = dict(session.async_questions)
                        if not current.recover_desktop_questions(session.offset, stat.st_size):
                            continue
                        session = current
                except OSError:
                    continue
            result.extend(session.async_questions.values())
        return result

    def state(self, window, query, running, full=False, wall_view=False, show_all=False, ids=None,
              feeds_full=False, feed_ids=None, source="all", feeds_none=False):
        if full:
            self.refresh(window, full=True)
        else:
            self.start()
        with self.lock:
            now = time.time()
            groups = self.groups(window, now)
            items = []
            desktop_ids = tuple(sorted({s.id for s in self.files.values()
                                        if is_desktop_session(s) and not is_subagent_session(s)})) if source != 'cli' else ()
            desktop = desktop_catalog(SESSION_ROOT.parent, desktop_ids, int(now // 3))
            for session in self.files.values():
                is_desktop = is_desktop_session(session)
                if (source == "cli" and is_desktop) or (source == "desktop" and not is_desktop):
                    continue
                metadata = desktop.get(session.id, {})
                if metadata.get('archived'):
                    continue
                if source == 'desktop' and (is_subagent_session(session) or not metadata.get('main', True)):
                    continue
                item = self.describe(session, groups.get(session.id, []), now, live=not feeds_none)
                if metadata and not metadata['main']:
                    item['auxiliary'] = True
                if not item['system_probe'] and item["last_activity"] >= cutoff(window, now):
                    items.append(use_desktop_name(item, metadata))
            count_running = sum(i["status"] == "running" for i in items)
            if running:
                items = [i for i in items if i["status"] == "running"]
            if query:
                items = [i for i in items if query in (i["title"] + " " + i["cwd"] + " " + i["id"] + " " + i["model"] + " " + " ".join(i["accounts"])).casefold()]
            items.sort(key=lambda i: i["last_activity"], reverse=True)
            accounts = self.account_stats(now)
            sessions = {s.id: s for s in self.files.values()}
            result = {"now": now, "window": window, "running": count_running,
                    "liveness_source": "locks" if self.lock_ids is not None else "heuristic",
                    "stats": self.header_counters(now) if self.log_updated else self.header_stats,
                     "accounts": accounts,
                    "pool_health": pool_health(accounts, now),
                    "quota_usage": self.quota_usage.snapshot,
                    "account_sources": {"summaries_rows": _EMAILS["rows"],
                                         "registered_groups": sum(a["registered"] for a in accounts),
                                         "log_only": sum(not a["registered"] for a in accounts)},
                    "sessions": items, "parsed_sessions": sum(s.caught_up or s.waiting_for_record_end for s in self.files.values()),
                    "total_sessions": len(self.files), "discovery_complete": self.discovered,
                    "metrics_ready": self.metrics_ready,
                    "speed_as_of": self.speed_as_of, "speed_source": "recent_successful_provider_output_including_reasoning",
                    "loading_sessions": sum(not (s.caught_up or s.waiting_for_record_end) for s in self.files.values()) + int(not self.discovered),
                    "warnings": self.warnings + ([self.log_warning] if self.log_warning else [])}
            if wall_view:
                # Reuse the single shared refresh above. Everything below reads caches only.
                if ids is not None:
                    items = [i for i in items if i["id"] in ids]
                elif not show_all:
                    items = [i for i in items if i["status"] in {"running", "idle"} or
                             (i["status"] in {"done", "stopped"} and i["last_activity"] >= now - 1800)]
                result["total"] = len(items)
                result["hidden"] = max(0, len(items) - 60)
                result["sessions"] = items[:60]
                result["recent"] = sum(i["status"] in {"done", "stopped"} and
                                       i["last_activity"] >= now - 1800 for i in result["sessions"])
            if feeds_full and feed_ids is None:
                feed_ids = set(i["id"] for i in items if i["status"] in {"running", "idle"} or
                               (i["status"] in {"done", "stopped"} and i["last_activity"] >= now - 1800))
                feed_ids = set(list(i["id"] for i in items if i["id"] in feed_ids)[:60])
            for item in result["sessions"]:
                # The full assistant message belongs to the detail endpoint.
                item.pop("last_assistant", None)
                count = 6 if wall_view or feeds_full and item["id"] in (feed_ids or set()) else 3
                session = sessions.get(item['id'])
                if not feeds_none and session and session.feed_status != item["status"]:
                    session.feed_cache = None
                    session.feed_cache = {3: self.feed(session, 3)}
                    session.feed_status = item["status"]
                item["timeline"] = [] if feeds_none else self.feed(session, count, live=wall_view)
                if not feeds_none:
                    if session and session.preview_cache is None:
                        session.preview_cache = self.conversation_preview(session)
                    item['conversation_preview'] = session.preview_cache if session else []
                item["feed_units"] = count
            if not feeds_none:
                # Resolve every visible source once for the response, then
                # project into fresh rows instead of mutating shared caches.
                combined = [entry for item in result['sessions']
                            for field in ('timeline', 'conversation_preview') for entry in item.get(field, [])]
                enriched = iter(self.enrich_source_titles(combined))
                for item in result['sessions']:
                    for field in ('timeline', 'conversation_preview'):
                        previous = item.get(field, [])
                        current = [next(enriched) for _ in previous]
                        if any(old is not new for old, new in zip(previous, current)):
                            item[field] = current
            return result

    def account_requests(self, account_key, window, offset=0, limit=50):
        """Only sanitized request projections; exact account identity, never email."""
        if (not isinstance(account_key, str) or not 1 <= len(account_key) <= 512
                or window not in WINDOWS or type(offset) is not int or not 0 <= offset <= 10000000
                or type(limit) is not int or not 1 <= limit <= 200):
            raise ValueError('Bộ lọc yêu cầu tài khoản không hợp lệ')
        self.start()
        with self.lock:
            known = {'id:' + str(key) for key in _EMAILS['map']}
            known.update(row['account_key'] for row in self.requests)
            if account_key not in known:
                return None
            since = cutoff(window, time.time())
            rows = [row for row in self.requests
                    if row['account_key'] == account_key and row['timestamp'] >= since]
            # Same bounded, already-sanitized field projection as chat request
            # history. Internal incremental-cache metadata never reaches UI.
            visible = self.request_sources(rows[offset:offset + limit])
            return {'account_key': account_key, 'window': window, 'requests': visible,
                    'offset': offset, 'limit': limit, 'request_total': len(rows),
                    'has_more': offset + limit < len(rows), 'stats': counters(rows)}

    def detail(self, session_id, window, offset=0, limit=100, requests_only=False, full_call=None, recent=MAX_ENTRIES, entries_only=False):
        self.start()
        self.ensure_selected_session(session_id)
        if full_call is not None:
            return self.full_call(session_id, full_call)
        with self.lock:
            now = time.time()
            thread = "" if session_id == "unknown" else session_id
            rows = list(self.groups(window, now).get(thread, []))
            session = next((s for s in self.files.values() if s.id == session_id), None)
        if session is None and not rows:
            return None
        page = {"requests": self.request_sources(rows[offset:offset + limit]), "request_total": len(rows), "offset": offset,
                "limit": limit, "has_more": offset + limit < len(rows)}
        if requests_only:
            return page
        if session is None:
            item = {"id": session_id, "title": ('Log API · ' + session_id[:8]) if session_id != 'unknown' else 'Log API không có mã hội thoại', "local": False,
                    "request_only": True,
                    "status": "unknown", "cwd": "", "project": "", "model": rows[0]["model"],
                    "start": rows[-1]["timestamp"], "last_activity": rows[0]["timestamp"],
                    "current_account": rows[0]["account"], "current_account_key": rows[0]["account_key"],
                    "current_speed_tps": self.account_speed(rows[0]["account_key"], now)['speed_tps'],
                    "pending_call": None, "pending_calls": [], "drafting_since": None,
                    "accounts": sorted({r["account"] for r in rows}), "account_keys": sorted({r["account_key"] for r in rows}), **counters(rows)}
            return {"session": item, "timeline": [], "entries_seen": 0, "skipped_lines": 0, **page}
        tail = list(session.timeline)[-max(1, min(MAX_ENTRIES, recent)):]
        units = self.rendered_units(session, now=now, raw_limit=len(tail) or 1, enrich_sources=False)
        if entries_only:
            # The client reconstructs groups from the exact raw tail already;
            # sending both copies doubles text and every collapsed call record.
            units = [unit for unit in units if unit['kind'] == 'live']
        item = self.describe(session, rows, now)
        if is_subagent_session(session):
            agent = AGENT_THREADS.metadata(session.id)
            if agent and agent.get('is_agent'):
                item.update(agent_path=agent['agent_path'], agent_role=agent['role'], parent_id=agent['parent_id'], agent_name=agent['name'])
        if is_desktop_session(session) and not is_subagent_session(session):
            names = desktop_catalog(SESSION_ROOT.parent, (session.id,), int(now // 3))
            use_desktop_name(item, names.get(session.id, {}))
        history_entries = [self.history_entry(e, session.history_version) for e in tail]
        enriched = self.enrich_source_titles(units + history_entries)
        units, history_entries = enriched[:len(units)], enriched[len(units):]
        return {"session": item,
                "timeline": units, "raw_count": len(tail),
                # Delivery reconciliation must not lose a user echo when many
                # tool records push it beyond the small visible recent page.
                "user_messages": [{k: e[k] for k in ('kind', 'sequence', 'image_count', 'text_digest', 'request_digest', 'attachment_names') if k in e}
                                  if e.get('text_digest') else self.history_entry(e, session.history_version) for e in session.user_messages],
                "history_entries": history_entries, "history_before": session.entries_seen - len(tail),
                "history_version": session.history_version, "tool_count": session.tool_count,
                "parsed_bytes": session.offset,
                "entries_seen": session.entries_seen, "skipped_lines": session.skipped, **page}


MONITOR = Monitor()
SEARCH_REQUESTS = LatestSearchRequests()
CONTROL_FOLDER = DATA_FOLDER
UPDATES = UpdateChecker(CONTROL_FOLDER)
ANDROID_UPDATES = AndroidUpdates(ROOT)
AGENT_THREADS = AgentThreads(SESSION_ROOT.parent)
THREAD_TIMERS = ThreadTimers()
# The installed application uses a user-profile path shared with packaged and
# unpackaged launches. Isolated test profiles retain their own auth storage.
_stable_auth = (getattr(sys, 'frozen', False)
                and CONTROL_FOLDER.parent == Path.home() / 'AppData' / 'Local')
CONTROL_AUTH = ControlAuth(CONTROL_FOLDER, session_file=(Path.home() / '.cockdex' / 'control-auth-sessions.json') if _stable_auth else None)
PUSH = PushAlerts(CONTROL_FOLDER, CONTROL_AUTH.push_tokens, lambda: get_connection_identity()['server_id'])
NOTIFICATION_PREFERENCES = NotificationPreferences(CONTROL_FOLDER)
NOTIFIER = WindowsNotifier(ROOT, push=PUSH, preferences=NOTIFICATION_PREFERENCES.snapshot)
CONTROL = Controller(CONTROL_FOLDER, ROOT, notifier=NOTIFIER)


PET_NOTICES = ActivityLedger(CONTROL_FOLDER)


def pet_activity():
    """Status projection only, independent of transcript/API serialization."""
    with CONTROL.lock:
        pending_ids = {item['thread_id']: item.get('key') or str(item.get('created_at')) for item in CONTROL.pending.values() if item.get('state') == 'pending'}
        threads = [{'id': item['id'], 'title': item.get('title', 'Chat'), 'status': item.get('status'),
                    'revision': (item.get('messages') or [{}])[-1].get('id', ''), 'request_marker': pending_ids.get(item['id'])}
                   for item in CONTROL.threads.values()]
    external = globals().get('EXTERNAL')
    if external:
        pending_ids.update({item['thread_id']: item['key'] for item in external.relay_pending()
                            if item.get('state') == 'pending'})
        with external.cli.lock:
            pending_ids.update({item['thread_id']: item.get('key') for item in external.cli.pending.values() if item.get('state') == 'pending'})
            threads.extend({'id': item['id'], 'title': item.get('title', 'Chat'), 'status': item.get('status'),
                            'revision': (item.get('messages') or [{}])[-1].get('id', ''),
                            'request_marker': pending_ids.get(item['id'])}
                           for item in external.cli.threads.values() if item['id'] not in {row['id'] for row in threads})
    now = time.time()
    with MONITOR.lock:
        sessions = list(MONITOR.files.values())
        locks = MONITOR.lock_ids
    controlled_ids = {item['id'] for item in threads}
    for session in sessions:
        summary = session.summary(now, locks)
        status = summary['status']
        if summary['id'] not in controlled_ids:
            threads.append({'id': summary['id'], 'title': safe_text(str(summary.get('title', 'Chat')), 120),
                            'status': status, 'last_activity': summary.get('last_activity', 0),
                            'revision': str(summary.get('entries_seen', 0)),
                            'request_marker': pending_ids.get(summary['id'])})
    activity = PET_NOTICES.observe(threads, now)
    top = activity[0]['status'] if activity else 'idle'
    state = {'needs_attention': 'needs_attention', 'blocked': 'failed', 'ready': 'done', 'running': 'running', 'idle': 'idle'}[top]
    return {'pet_state': state, 'pending': bool(pending_ids), 'threads': threads, 'activity': activity[:64]}


PET = PetManager(ROOT, CONTROL_FOLDER, pet_activity)


def hidden_control_probes(threads, pending_ids):
    candidates = {row['id']: row for row in threads
                  if row.get('title') == HEALTH_PROBE_PROMPT and row.get('status') in {'idle', 'done', 'stopped', 'disconnected'}
                  and row['id'] not in pending_ids}
    hidden = {thread_id for thread_id, row in candidates.items() if verified_probe_directory(row.get('cwd') or '')}
    unchecked = candidates.keys() - hidden
    if unchecked:
        with MONITOR.lock:
            sessions = [session for session in MONITOR.files.values() if session.id in unchecked]
        now = time.time()
        hidden.update(session.id for session in sessions if session.summary(now, set())['system_probe'])
    return sorted(hidden)


def known_pet_thread(thread_id):
    with CONTROL.lock:
        if thread_id in CONTROL.threads:
            return True
    with MONITOR.lock:
        return any(item.id == thread_id for item in MONITOR.files.values())


def open_pet_thread(thread_id):
    import subprocess
    import sys
    from urllib.parse import urlencode
    with CONTROL.lock:
        controlled = thread_id in CONTROL.threads
    uri = 'cockdex://request?' + urlencode({'thread': thread_id, 'view': 'control' if controlled else 'session'})
    runner = Path(sys.executable)
    if not getattr(sys, 'frozen', False) and runner.name.lower() == 'python.exe':
        runner = runner.with_name('pythonw.exe')
    command = [str(runner), uri] if getattr(sys, 'frozen', False) else [str(runner), str(ROOT / 'launcher.pyw'), uri]
    subprocess.Popen(command, cwd=str(ROOT), close_fds=True, stdin=subprocess.DEVNULL,
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                     creationflags=0x08000000 if os.name == 'nt' else 0)


def open_pet_settings():
    import subprocess
    runner = Path(sys.executable)
    if not getattr(sys, 'frozen', False) and runner.name.lower() == 'python.exe':
        runner = runner.with_name('pythonw.exe')
    uri = 'codexpoolmonitor://settings?section=pet'
    command = [str(runner), uri] if getattr(sys, 'frozen', False) else [str(runner), str(ROOT / 'launcher.pyw'), uri]
    subprocess.Popen(command, cwd=str(ROOT), close_fds=True, stdin=subprocess.DEVNULL,
                     stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                     creationflags=0x08000000 if os.name == 'nt' else 0)


PET_ACTIONS = PetActions(CONTROL, CONTROL_FOLDER, open_pet_thread, known_pet_thread, open_pet_settings)

_DESKTOP_PREF = None
_DESKTOP_PREF_LOCK = threading.Lock()


def desktop_preferences():
    global _DESKTOP_PREF
    with _DESKTOP_PREF_LOCK:
        if _DESKTOP_PREF is None:
            import sys
            from desktop import StartupPreference
            runner = Path(sys.executable)
            if not getattr(sys, 'frozen', False) and runner.name.lower() == 'python.exe':
                runner = runner.with_name('pythonw.exe')
            command = ([str(runner), '--background'] if getattr(sys, 'frozen', False)
                       else [str(runner), str(ROOT / 'launcher.pyw'), '--background'])
            _DESKTOP_PREF = StartupPreference(CONTROL_FOLDER, launch_command=command)
        return _DESKTOP_PREF


def _resume_writer_state(path):
    """Probe an existing writer lock without creating, writing or removing it.

    Codex rollout/writer_lock.rs uses an exclusive OS lock; Drop can intentionally
    leave an unlocked file behind. A short shared probe distinguishes that stale
    file from a live writer. thread/resume still acquires Codex's exclusive lock,
    so a writer appearing after this advisory probe cannot be attached twice.
    """
    try:
        with path.open('rb') as stream:
            if os.name == 'nt':
                import ctypes
                from ctypes import wintypes
                import msvcrt

                class Overlapped(ctypes.Structure):
                    _fields_ = [('Internal', ctypes.c_size_t), ('InternalHigh', ctypes.c_size_t),
                                ('Offset', wintypes.DWORD), ('OffsetHigh', wintypes.DWORD),
                                ('hEvent', wintypes.HANDLE)]

                kernel = ctypes.WinDLL('kernel32', use_last_error=True)
                lock = kernel.LockFileEx
                lock.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.DWORD,
                                 wintypes.DWORD, wintypes.DWORD, ctypes.POINTER(Overlapped)]
                lock.restype = wintypes.BOOL
                unlock = kernel.UnlockFileEx
                unlock.argtypes = [wintypes.HANDLE, wintypes.DWORD, wintypes.DWORD,
                                   wintypes.DWORD, ctypes.POINTER(Overlapped)]
                unlock.restype = wintypes.BOOL
                handle, overlap = msvcrt.get_osfhandle(stream.fileno()), Overlapped()
                if not lock(handle, 1, 0, 0xffffffff, 0xffffffff, ctypes.byref(overlap)):
                    return 'active' if ctypes.get_last_error() in {32, 33} else 'unknown'
                if not unlock(handle, 0, 0xffffffff, 0xffffffff, ctypes.byref(overlap)):
                    return 'unknown'
            else:
                import fcntl
                try:
                    fcntl.flock(stream.fileno(), fcntl.LOCK_SH | fcntl.LOCK_NB)
                except BlockingIOError:
                    return 'active'
                fcntl.flock(stream.fileno(), fcntl.LOCK_UN)
        return 'idle'
    except FileNotFoundError:
        return 'idle'
    except OSError as failure:
        return 'active' if getattr(failure, 'winerror', None) in {32, 33} else 'unknown'


def _resume_rollout_metadata(thread_id, require_source=False):
    """Resolve only the selected ID, outside the moving two-day monitor cache."""
    with MONITOR.lock:
        session = next((s for s in MONITOR.files.values() if s.id == thread_id), None)
        if session and session.originator and not require_source:
            return session.summary(time.time(), set())
        cached_path = getattr(session, 'path', None) if session else None
    paths = [cached_path] if cached_path else []
    indexed = {}
    # The Codex thread table is indexed by ID. Read one row, never copy or scan
    # the database, and never touch account/auth state.
    for database in sorted(SESSION_ROOT.parent.glob('state_[0-9]*.sqlite'), reverse=True)[:3]:
        connection = None
        try:
            connection = sqlite3.connect(database.resolve().as_uri() + '?mode=ro', uri=True, timeout=.1)
            row = connection.execute('SELECT rollout_path, cwd, title FROM threads WHERE id=? LIMIT 1',
                                     (thread_id,)).fetchone()
            if row:
                paths.append(Path(row[0]))
                indexed = {'cwd': row[1] or '', 'title': row[2] or ''}
                break
        except (OSError, sqlite3.Error, TypeError, ValueError):
            pass
        finally:
            if connection:
                connection.close()
    # UUIDv7 timestamps locate the creation day directly when the index is absent.
    try:
        identifier = uuid.UUID(thread_id)
        if identifier.version == 7:
            created = datetime.fromtimestamp((identifier.int >> 80) / 1000).date()
            for delta in (-1, 0, 1):
                folder = SESSION_ROOT / (created + timedelta(days=delta)).strftime('%Y/%m/%d')
                paths.extend(folder.glob('rollout-*' + thread_id + '.jsonl'))
    except (ValueError, OSError, OverflowError):
        pass
    allowed = [resolved_session_path(SESSION_ROOT), resolved_session_path(SESSION_ROOT.parent / 'archived_sessions')]
    for path in paths[:12]:
        try:
            if (path.is_symlink() or path.suffix != '.jsonl' or path.stem[-36:] != thread_id
                    or not any(resolved_session_path(path).is_relative_to(root) for root in allowed)):
                continue
            with path.open('rb') as source:
                line = source.readline(MAX_LINE + 1)
            if len(line) > MAX_LINE:
                continue
            header = json.loads(line)
            metadata = header.get('payload', {})
            if header.get('type') != 'session_meta' or metadata.get('id') != thread_id:
                continue
            originator = metadata.get('originator', '')
            if not isinstance(originator, str) or not originator:
                continue
            result = {'desktop': desktop_launch_source(originator, metadata.get('source')),
                      'cwd': safe_text(metadata.get('cwd') or indexed.get('cwd'), 32000),
                      'title': safe_text(indexed.get('title') or 'Phiên CLI ' + thread_id[:8], 200)}
            if require_source:
                source = metadata.get('source')
                subagent = source.get('subagent') if isinstance(source, dict) else None
                spawn = subagent.get('thread_spawn') if isinstance(subagent, dict) else None
                spawn = spawn if isinstance(spawn, dict) else {}
                parent_values = (spawn.get('parent_thread_id'), metadata.get('forked_from_id'),
                                 metadata.get('attached_thread_parent_id'))
                parents = {value for value in parent_values
                           if isinstance(value, str) and ID_PATTERN.fullmatch(value)}
                # These internal fields come only from the exact owner's header,
                # never inherited session_meta or moving monitor summaries.
                result['_verified_parent_id'] = next(iter(parents)) if len(parents) == 1 else None
                result['_verified_is_agent'] = bool(subagent is not None or source == 'subagent'
                                                    or metadata.get('thread_source') == 'subagent'
                                                    or (spawn.get('agent_path') or metadata.get('agent_path')) and parents)
                result['_verified_parent_conflict'] = len(parents) > 1 or any(
                    value is not None and (not isinstance(value, str) or not ID_PATTERN.fullmatch(value))
                    for value in parent_values)
            return result
        except (OSError, ValueError, TypeError, AttributeError):
            pass
    return None


def control_resume_candidate(thread_id, owned=False):
    if not isinstance(thread_id, str) or not ID_PATTERN.fullmatch(thread_id):
        return {'eligible': False, 'reason': 'Định danh phiên không hợp lệ.', 'code': 'invalid_id'}
    if owned:
        with CONTROL.lock:
            if thread_id not in CONTROL.threads:
                return {'eligible': False, 'code': 'not_owned', 'reason': 'Cockdex không sở hữu phiên này.'}
    item = _resume_rollout_metadata(thread_id, require_source=owned)
    if not item:
        return {'eligible': False, 'code': 'missing_rollout',
                'reason': 'Chưa tìm thấy hội thoại CLI trên máy này. Dòng thống kê API không đủ để tiếp tục phiên.'}
    if item['desktop'] and not owned:
        return {'eligible': False, 'code': 'desktop',
                'reason': 'Phiên Desktop đang được ứng dụng Codex quản lý; chỉ xem'}
    writer = _resume_writer_state(LOCK_ROOT / (thread_id + '.lock'))
    if writer == 'active':
        return {'eligible': False, 'code': 'active_writer',
                'reason': 'Phiên CLI còn mở hoặc đang chạy. Đóng phiên ở ứng dụng cũ trước khi tiếp tục tại Cockdex.'}
    if writer != 'idle':
        return {'eligible': False, 'code': 'writer_state_unknown',
                'reason': 'Chưa xác minh được quyền ghi phiên CLI. Thử lại sau; phiên vẫn chỉ xem để tránh chạy đồng thời.'}
    return {'eligible': True, 'cwd': item['cwd'], 'title': item['title']}


CONTROL.resume_guard = control_resume_candidate
CONTROL.idle_resume_guard = lambda thread_id: control_resume_candidate(thread_id, owned=True)


def _agent_orchestrator_metadata(thread_id, agent):
    """Resolve the nearest non-agent Desktop owner from two authoritative sources."""
    current_id, current, seen = thread_id, agent, {thread_id}
    for _ in range(8):
        rollout = _resume_rollout_metadata(current_id, require_source=True)
        parent_id = current.get('parent_id')
        if (current.get('id') != current_id or not rollout or rollout.get('_verified_parent_conflict')
                or not rollout.get('_verified_is_agent')
                or rollout.get('_verified_parent_id') != parent_id
                or not isinstance(parent_id, str) or not ID_PATTERN.fullmatch(parent_id)
                or parent_id in seen):
            return {}
        seen.add(parent_id)
        parent = AGENT_THREADS.metadata(parent_id)
        parent_rollout = _resume_rollout_metadata(parent_id, require_source=True)
        if not parent or parent.get('id') != parent_id or not parent_rollout:
            return {}
        if not parent.get('is_agent'):
            if (not parent_rollout.get('desktop') or parent_rollout.get('_verified_is_agent')
                    or parent_rollout.get('_verified_parent_conflict')):
                return {}
            catalog = desktop_catalog(SESSION_ROOT.parent, (parent_id,), int(time.time() // 5))
            named = use_desktop_name(dict(parent_rollout), catalog.get(parent_id, {}))
            return {'orchestrator_parent_id': parent_id, 'orchestrator_parent_name': named.get('title', '')}
        current_id, current = parent_id, parent
    return {}


def request_owner_metadata(thread_id):
    """Use the Desktop sidebar name instead of the rollout's first message."""
    owner = _resume_rollout_metadata(thread_id)
    agent = AGENT_THREADS.metadata(thread_id)
    if agent and agent.get('is_agent'):
        if not owner and MONITOR.ensure_selected_session(thread_id):
            owner = _resume_rollout_metadata(thread_id)
        if not owner:
            return None
        orchestration = _agent_orchestrator_metadata(thread_id, agent)
        desktop = bool(owner.get('desktop') or orchestration)
        return {**owner, 'desktop': desktop, 'source': 'subagent', 'agent_name': agent['name'],
                'agent_path': agent['agent_path'], 'parent_id': agent['parent_id'],
                'title': 'Agent · ' + agent['name'], **orchestration}
    if owner and owner.get('desktop'):
        catalog = desktop_catalog(SESSION_ROOT.parent, (thread_id,), int(time.time() // 5))
        owner = use_desktop_name(dict(owner), catalog.get(thread_id, {}))
    return owner


PERMISSION_HOOK = PermissionHook(CONTROL_FOLDER, request_owner_metadata, NOTIFIER)
HUMAN_INPUT = HumanInput(request_owner_metadata, NOTIFIER)


def completed_tasks():
    with MONITOR.lock:
        sessions = tuple(MONITOR.files.values())
    rows = []
    for session in sessions:
        if (not (session.caught_up or session.waiting_for_record_end)
                or not is_desktop_session(session) or is_subagent_session(session)
                or session.summary(time.time(), set())['system_probe']):
            continue
        if session.id not in CONTROL.threads:
            rows.extend({'thread_id': session.id, 'turn_id': event['turn_id'], 'at': event['at'],
                         'title': session.title, 'body': event.get('body', ''), 'status': 'completed'}
                        for event in session.completions if event.get('status') == 'completed')
        # Revocation must survive a backend restart and is independent of
        # current ownership or the notification worker's in-memory send ledger.
        rows.extend({'thread_id': session.id, **event} for event in session.revoked_completions)
    return rows


def enrich_control_messages(value):
    """Use the same verified provenance on owned/CLI and read-only transcripts."""
    messages = [message for thread in value.get('threads', ()) for message in thread.get('messages', ())
                if message.get('role') == 'collaborator' or message.get('kind') == 'collaborator']
    if messages:
        enriched = MONITOR.enrich_source_titles([{**message, 'kind': 'collaborator'} for message in messages])
        for message, projected in zip(messages, enriched):
            message.clear();message.update(projected);message['role'] = 'collaborator'
    return value


def project_control_transcript(thread):
    """Merge missing native collaborator records using the selected rollout order.

    Controller item IDs (or unique exact role/body matches) anchor order. We do
    not guess a rollout position when none of its messages matches this owner.
    Live provisional/delta messages remain in their existing relative order.
    """
    with MONITOR.lock:
        session = next((item for item in MONITOR.files.values() if item.id == thread.get('id')), None)
    if session is None:
        return thread
    timeline = tuple(session.timeline)
    collaborators = [entry for entry in timeline if entry['kind'] == 'collaborator'
                     and entry.get('owner_thread_id', thread['id']) == thread['id']]
    if not collaborators:
        return thread
    by_identifier, by_body = {}, {}
    for entry in timeline:
        for key in ('message_id', 'call_id', 'native_item_id'):
            if entry.get(key):
                by_identifier.setdefault(entry[key], entry['sequence'])
        if entry['kind'] in {'user', 'assistant'} and not entry.get('text_more'):
            by_body.setdefault((entry['kind'], entry['text']), []).append(entry['sequence'])
    raw = list(thread.get('messages', ()))
    positions = []
    for message in raw:
        position = by_identifier.get(message.get('id')) or by_identifier.get(message.get('native_item_id'))
        if position is None:
            matches = by_body.get((message.get('role'), message.get('text')), ())
            if len(matches) == 1:
                position = matches[0]
        positions.append(position)
    if not any(position is not None for position in positions):
        return thread
    # Fill unindexed runs between known neighbors without changing their order.
    start = 0
    while start < len(positions):
        if positions[start] is not None:
            start += 1;continue
        end = start
        while end < len(positions) and positions[end] is None:
            end += 1
        left = positions[start-1] if start else (positions[end]-1 if end<len(positions) else 0)
        right = positions[end] if end<len(positions) else max(left+1,session.entries_seen+1)
        for index in range(start,end):
            positions[index] = (right+index-start if end==len(positions)
                                else left+(right-left)*(index-start+1)/(end-start+1))
        start = end
    candidates = {entry['message_id']: entry for entry in collaborators if entry.get('message_id')}
    existing = {message.get('message_id') or message.get('id') for message in raw if message.get('role') == 'collaborator'}
    merged = [(position,index,message) for index,(position,message) in enumerate(zip(positions,raw))]
    for index,(identifier,entry) in enumerate(candidates.items(),len(raw)):
        if identifier in existing:
            continue
        projected = {key: value for key,value in entry.items() if key in {
            'kind','text','timestamp','sequence','text_more',*COLLABORATOR_FIELDS}}
        projected.update(id=identifier, role='collaborator', history_version=session.history_version)
        merged.append((entry['sequence'],index,projected))
    thread['messages'] = [message for _,_,message in sorted(merged,key=lambda row:(row[0],row[1]))]
    return thread


EXTERNAL = ExternalControl(CONTROL_FOLDER / 'external-control', ROOT, CONTROL.command[0],
                           request_owner_metadata, NOTIFIER, question_reader=MONITOR.desktop_questions,
                           permission_hook=PERMISSION_HOOK, human_input=HUMAN_INPUT, completion_reader=completed_tasks,
                           attachment_preparer=lambda body: ATTACHMENTS.prepare(body))
ATTACHMENTS = Attachments(CONTROL_FOLDER / 'attachments',
                          lambda thread_id: CONTROL.threads.get(thread_id) or request_owner_metadata(thread_id))
NOTIFICATION_CONTROL = NotificationControl(CONTROL, EXTERNAL, PERMISSION_HOOK, HUMAN_INPUT, NOTIFIER, auth=CONTROL_AUTH)
CHAT_CONTROLS = ChatControls(CONTROL_FOLDER / 'chat-controls', CONTROL, EXTERNAL)
WATCHDOG_ADAPTER = DesktopWatchdogAdapter(MONITOR, EXTERNAL, AGENT_THREADS, desktop_catalog,
                                          SESSION_ROOT.parent, is_desktop_session, is_subagent_session)
WATCHDOG = Watchdog(CONTROL_FOLDER / 'watchdog.sqlite', WATCHDOG_ADAPTER.read_candidates,
                    WATCHDOG_ADAPTER.send, lambda message: None,
                    repair=None)
SUBAGENT_RECOVERY = SubagentRecovery(CONTROL_FOLDER / 'subagent-recovery.sqlite', MONITOR, EXTERNAL,
                                     AGENT_THREADS, is_subagent_session)


_IDENTITY_LOCK = threading.Lock()


def get_connection_identity():
    """Private identity getter shared with discovery, never an unauth JSON response."""
    with _IDENTITY_LOCK:
        identity_path = CONTROL_FOLDER / 'connection-identity.json'
        identity = {}
        try:
            identity = json.loads(identity_path.read_text(encoding='utf-8'))
            server_id = str(uuid.UUID(identity.get('server_id') or identity.get('id')))
        except (OSError, ValueError, KeyError, TypeError, AttributeError):
            server_id = str(uuid.uuid4())
            identity = {}
        secret = identity.get('proof_secret')
        if not isinstance(secret, str) or not re.fullmatch('[0-9a-f]{64}', secret):
            secret = secrets.token_hex(32)
        value = {'server_id': server_id, 'proof_secret': secret}
        if value != identity:
            identity_path.parent.mkdir(parents=True, exist_ok=True)
            temporary = None
            try:
                with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=identity_path.parent,
                                                 prefix='.connection-', suffix='.tmp', delete=False) as output:
                    temporary = output.name
                    json.dump(value, output, separators=(',', ':'))
                    output.flush()
                    os.fsync(output.fileno())
                os.replace(temporary, identity_path)
            finally:
                if temporary and os.path.exists(temporary):
                    os.unlink(temporary)
        return value


def get_connection_info():
    """Discovery integration hook; only authenticated callers receive this data."""
    origins = []
    for host in sorted(REMOTE_PROXY_HOSTS):
        # Preserve the configured transport. Tailscale Serve on port 8765 is
        # commonly HTTP; advertising it as HTTPS makes Android reject the
        # paired route before proof, especially after a hotspot network change.
        scheme = 'https' if host.rsplit(':', 1)[-1] == '443' or ':' not in host else 'http'
        origins.append(scheme + '://' + host)
    return {**get_connection_identity(), 'origins': origins}


def content_security_policy():
    # Alias probes carry no credentials and target only this PC's advertised
    # addresses. Never enable arbitrary HTTP(S) destinations for the renderer.
    origins = []
    try:
        values = get_connection_info().get('origins', [])
        for value in values[:16] if isinstance(values, list) else []:
            if not isinstance(value, str) or len(value) > 512 or re.search(r"[\s'\";\\]", value):
                continue
            parsed = urlsplit(value)
            if (parsed.scheme not in ('http', 'https') or not parsed.hostname
                    or parsed.username is not None or parsed.password is not None
                    or parsed.path not in ('', '/') or parsed.query or parsed.fragment
                    or not re.fullmatch(r'[A-Za-z0-9.\-:\[\]]+', parsed.netloc)
                    or parsed.port is not None and not 1 <= parsed.port <= 65535):
                continue
            origin = parsed.scheme + '://' + parsed.netloc
            if origin not in origins:
                origins.append(origin)
    except (OSError, ValueError, TypeError, AttributeError):
        pass
    connect = ' '.join(["'self'", *origins])
    return "default-src 'none'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src " + connect + "; frame-ancestors 'none'; base-uri 'none'; form-action 'none'"


class Handler(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'

    def setup(self):
        super().setup()
        # Reuse framed GET connections instead of closing immediately after a
        # large LAN response; idle clients cannot keep a worker indefinitely.
        self.connection.settimeout(15)

    def log_message(self, fmt, *args):
        pass

    def send_body(self, status, body, content_type, cookie=None, cache_control="no-store"):
        # Pairing/auth responses never share compression with conversation data.
        route = urlsplit(self.path).path
        compressible = route in {'/', '/form-fields.js', '/control.js', '/view-options.js', '/accounts.js',
            '/chat-shell.js', '/chat-filters.js', '/control.css', '/chat-controls.js', '/chat-controls.css', '/view-options.css',
            '/accounts.css', '/chat-shell.css', '/chat-filters.css', '/command-palette.js', '/command-palette.css', '/chat-search.js', '/chat-search.css',
            '/api/state', '/api/wall', '/api/session', '/api/requests', '/api/history',
            '/api/chat-search', '/api/chat-search-context'}
        accepted = any(part.strip().split(';')[0].strip().lower() == 'gzip'
                       and not re.search(r';\s*q=0(?:\.0*)?\s*$', part)
                       for part in self.headers.get('Accept-Encoding', '').split(','))
        encoded = status == 200 and compressible and len(body) >= 1024 and accepted
        if encoded:
            body = gzip.compress(body, compresslevel=5, mtime=0)
        self.send_response(status)
        self.send_header("Content-Type", content_type)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", cache_control)
        if self.close_connection:
            self.send_header('Connection', 'close')
        vary = (['Cookie'] if cache_control != "no-store" else []) + (['Accept-Encoding'] if compressible else [])
        if vary:
            self.send_header("Vary", ', '.join(vary))
        if encoded:
            self.send_header('Content-Encoding', 'gzip')
        if cookie:
            self.send_header("Set-Cookie", cookie)
        self.send_header("X-Content-Type-Options", "nosniff")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Content-Security-Policy", content_security_policy())
        try:
            self.end_headers()
            self.wfile.write(body)
        except (ConnectionError, TimeoutError):
            pass

    def json(self, status, data, cookie=None):
        self.send_body(status, json.dumps(data, ensure_ascii=False, allow_nan=False, separators=(",", ":")).encode("utf-8"), "application/json; charset=utf-8", cookie=cookie)

    def request_origin(self):
        """Validate peer and authority before trusting LAN or tailnet traffic."""
        try:
            peer = ipaddress.ip_address(self.client_address[0])
        except ValueError:
            raise ControlError('Nguồn truy cập không được phép', 403)
        networks = ('10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', '100.64.0.0/10')
        private = peer.version == 4 and any(peer in ipaddress.ip_network(net) for net in networks)
        if not (peer.is_loopback or private) or len(self.headers.get_all('Host', [])) != 1:
            raise ControlError('Nguồn truy cập không được phép', 403)
        host = self.headers.get('Host', '').lower()
        port = self.server.server_port
        loopback_hosts = {'127.0.0.1:' + str(port), 'localhost:' + str(port)}
        if host in loopback_hosts:
            if not peer.is_loopback:
                raise ControlError('Host không hợp lệ', 403)
            return 'http://' + host
        if host in REMOTE_PROXY_HOSTS:
            forwarded = self.headers.get('X-Forwarded-Proto', '')
            scheme = 'https' if (peer.is_loopback and forwarded == 'https') or host.endswith(':443') or ':' not in host else 'http'
            authority = host[:-4] if scheme == 'https' and host.endswith(':443') else host
            return scheme + '://' + authority
        try:
            from discovery import get_private_ipv4s
            addresses = get_private_ipv4s()
        except ImportError:
            addresses = []
        if host not in {str(address) + ':' + str(port) for address in addresses}:
            raise ControlError('Host không hợp lệ', 403)
        return 'http://' + host

    def control_context(self, write=False):
        expected_origin = self.request_origin()
        host = self.headers.get('Host', '').lower()
        local_hosts = {'127.0.0.1:' + str(self.server.server_port), 'localhost:' + str(self.server.server_port)}
        loopback = self.client_address[0] in {'127.0.0.1', '::1'}
        local = loopback and host in local_hosts
        if self.headers.get('Sec-Fetch-Site') == 'cross-site':
            raise ControlError('Nguồn truy cập không được phép', 403)
        origin = self.headers.get('Origin')
        if write and origin != expected_origin:
            raise ControlError('Origin không hợp lệ', 403)
        cookies = SimpleCookie()
        try:
            cookies.load(self.headers.get('Cookie', ''))
        except Exception:
            pass
        token = cookies.get('monitor_control')
        token = token.value if token else ''
        return local, token

    def _session_cookie(self, token, max_age=604800):
        if max_age and CONTROL_AUTH.is_paired(token):
            max_age = CONTROL_AUTH.PAIRED_SECONDS
        cookie = f'monitor_control={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={max_age}'
        if self.request_origin().startswith('https:'):
            cookie += '; Secure'
        return cookie

    def do_POST(self):
        # A rejected POST may still have an unread body. Never reuse its socket.
        self.close_connection = True
        try:
            local, token = self.control_context(write=True)
            if self.headers.get('Content-Type', '').split(';')[0] != 'application/json':
                raise ControlError('Cần JSON', 415)
            if self.headers.get('Transfer-Encoding'):
                raise ControlError('Không hỗ trợ kiểu truyền này')
            size = int(self.headers.get('Content-Length', '0'))
            route = urlsplit(self.path).path
            # Image turns are sent as bounded data URLs. Keep the overall
            # request capped while allowing the client-side resized images.
            limit = 28 * 1024 * 1024 if route == '/api/control/upload' else 8 * 1024 * 1024 if route in {'/api/control/action', '/api/control/external/action'} else 128 * 1024
            if not 0 < size <= limit:
                raise ControlError('Yêu cầu quá lớn hoặc trống', 413)
            if route == '/api/control/upload' and not CONTROL_AUTH.check(token, self.headers.get('X-Monitor-CSRF', '')):
                raise ControlError('Cần ghép nối thiết bị để tải tệp', 401)
            self.connection.settimeout(10)
            body = json.loads(self.rfile.read(size), parse_constant=lambda _: (_ for _ in ()).throw(ValueError()))
            if not isinstance(body, dict):
                raise ControlError('JSON không hợp lệ')
            if route == '/api/control/human-input':
                keys = self.headers.get_all('X-Cockdex-Hook', [])
                if not local or len(keys) != 1 or not PERMISSION_HOOK.authorized(keys[0]):
                    raise ControlError('Kết nối câu hỏi không hợp lệ.', 403)
                action = body.get('action')
                if action not in {'create', 'poll', 'cancel'}:
                    raise ControlError('Thao tác câu hỏi không hợp lệ.')
                self.json(200, getattr(HUMAN_INPUT, action)(body))
                return
            if route == '/api/control/desktop-permission-hook':
                keys = self.headers.get_all('X-Cockdex-Hook', [])
                if not local or len(keys) != 1 or not PERMISSION_HOOK.authorized(keys[0]):
                    raise ControlError('Kết nối hook không hợp lệ.', 403)
                def connected():
                    # The hook sends one request, then waits for its response. A
                    # readable socket signals disconnect or unexpected data.
                    return not select.select([self.connection], [], [], 0)[0]
                decision = PERMISSION_HOOK.wait(body, connected=connected)
                self.json(200, {'decision': decision})
                return
            if route == '/api/control/pair/request':
                pending = CONTROL_AUTH.request_pair(body.get('nonce'), body.get('label', 'Điện thoại'))
                if pending['state'] == 'pending':
                    NOTIFIER.show_pair(pending)
                self.json(200, pending)
                return
            if route == '/api/control/pair/status':
                self.json(200, CONTROL_AUTH.pair_status(body.get('request_id'), body.get('nonce')))
                return
            if route == '/api/control/pair/claim':
                token, csrf = CONTROL_AUTH.claim_pair(body.get('request_id'), body.get('nonce'))
                self.json(200, {'csrf': csrf, **get_connection_info()}, cookie=self._session_cookie(token))
                return
            if route == '/api/control/login':
                token, csrf = CONTROL_AUTH.login(body.get('code'), local=local)
                self.json(200, {'csrf': csrf}, cookie=self._session_cookie(token))
                return
            if route == '/api/control/pet/action':
                with PET.lock:
                    key = self.headers.get('X-Cockpit-Pet', '')
                    valid = bool(local and key and PET.secret and secrets.compare_digest(key.encode(), PET.secret.encode()))
                if not valid:
                    raise ControlError('Kết nối thú cưng không hợp lệ', 401)
                self.json(200, PET_ACTIONS.perform(body))
                return
            csrf = self.headers.get('X-Monitor-CSRF', '')
            if not csrf or not CONTROL_AUTH.check(token, csrf):
                raise ControlError('Cần ghép nối thiết bị để điều khiển', 401)
            if route in {'/api/control/chat-controls/read', '/api/control/chat-controls/models',
                         '/api/control/chat-controls/commands', '/api/control/chat-controls/query',
                         '/api/control/chat-controls/action'}:
                if size > 32 * 1024:
                    raise ControlError('Yêu cầu điều khiển chat quá lớn.', 413)
                self.json(200, CHAT_CONTROLS.perform(route.rsplit('/', 1)[-1], body))
                return
            if route == '/api/control/upload':
                self.json(200, ATTACHMENTS.upload(body))
                return
            if route == '/api/control/unpair':
                if local:
                    raise ControlError('Hủy ghép nối trên thiết bị đã ghép', 403)
                CONTROL_AUTH.revoke(token)
                self.json(200, {'unpaired': True}, cookie=self._session_cookie('', max_age=0))
                return
            if route == '/api/control/notification-preferences':
                try:
                    value = (NOTIFICATION_PREFERENCES.update(body) if local
                             else CONTROL_AUTH.set_notification_preferences(token, body))
                except ValueError as exc:
                    raise ControlError(str(exc), 400)
                except OSError:
                    raise ControlError('Không lưu được cài đặt thông báo.', 500)
                self.json(200, value)
                return
            if route == '/api/control/watchdog':
                if set(body) != {'enabled'} or type(body.get('enabled')) is not bool:
                    raise ControlError('Cài đặt tự tiếp tục không hợp lệ.', 400)
                WATCHDOG.set_enabled(body['enabled'])
                self.json(200, WATCHDOG.status())
                return
            if route == '/api/control/push':
                device_token = body.get('token')
                if local or set(body) != {'token'} or (device_token is not None and not CONTROL_AUTH.valid_push_token(device_token)):
                    raise ControlError('Đăng ký thông báo không hợp lệ', 400)
                if device_token is not None and not PUSH.validate(device_token):
                    self.json(200, {'enabled': False})
                    return
                CONTROL_AUTH.set_push_token(token, device_token)
                self.json(200, {'enabled': device_token is not None})
                return
            if route == '/api/control/external/action':
                prepare_external_files = body.get('transport') != 'desktop-agent-parent'
                if prepare_external_files and body.get('attachments'):
                    owner = EXTERNAL.metadata(identifier(body.get('thread_id')))
                    prepare_external_files = bool(owner) and not EXTERNAL._is_agent(owner)
                if prepare_external_files:
                    body = ATTACHMENTS.prepare(body)
                if body.get('transport') == HUMAN_TRANSPORT and not local and not CONTROL_AUTH.is_paired(token):
                    raise ControlError('Cần thiết bị đã ghép nối để trả lời.', 403)
                if body.get('transport') == HOOK_TRANSPORT:
                    response = body.get('response')
                    defer = isinstance(response, dict) and response.get('decision') == 'defer'
                    if not defer and (local or not CONTROL_AUTH.is_paired(token)):
                        raise ControlError('Duyệt yêu cầu này trên điện thoại đã ghép nối.', 403)
                self.json(200, EXTERNAL.perform(body))
                return
            if route == '/api/control/notification/respond':
                self.json(200, NOTIFICATION_CONTROL.respond(body, local=local, paired=CONTROL_AUTH.is_paired(token)))
                return
            if route == '/api/control/pet':
                try:
                    self.json(200, PET.update(body))
                except ValueError as exc:
                    raise ControlError(str(exc), 400)
                return
            if route == '/api/control/pet/read':
                if set(body) != {'thread_id', 'revision'} or not isinstance(body.get('revision'), str) or len(body['revision']) > 160:
                    raise ControlError('Xác nhận đã đọc không hợp lệ')
                thread_id = body.get('thread_id')
                if not isinstance(thread_id, str) or not ID_PATTERN.fullmatch(thread_id):
                    raise ControlError('Mã hội thoại không hợp lệ')
                pet_activity()
                self.json(200, {'read': PET_NOTICES.read(thread_id, revision=body['revision'])})
                return
            if route == '/api/control/pet/runtime-stop':
                if not local:
                    raise ControlError('Dừng cửa sổ thú cưng trên máy tính', 403)
                PET.stop()
                self.json(200, PET.snapshot())
                return
            if route == '/api/control/desktop':
                if not local:
                    raise ControlError('Thiết lập khởi động trên máy tính', 403)
                if (not body or set(body) - {'startup', 'show_window'}
                        or any(not isinstance(value, bool) for value in body.values())):
                    raise ControlError('Thiết lập khởi động không hợp lệ')
                preferences = desktop_preferences()
                self.json(200, preferences.update(body.get('startup', preferences.snapshot()['enabled']), body.get('show_window')))
                return
            if route == '/api/control/desktop/shutdown':
                if not local:
                    raise ControlError('Thoát ứng dụng trên máy tính', 403)
                if set(body) - {'force'} or not isinstance(body.get('force', False), bool):
                    raise ControlError('Yêu cầu thoát không hợp lệ')
                with CONTROL.lock:
                    busy = any(item.get('status') == 'running' for item in CONTROL.threads.values()) or bool(CONTROL.pending)
                busy = busy or bool(PERMISSION_HOOK.pending())
                busy = busy or bool(HUMAN_INPUT.pending())
                if busy and not body.get('force'):
                    raise ControlError('Có tác vụ hoặc yêu cầu đang chờ. Thoát sẽ dừng các tác vụ do Cockdex quản lý.', 409)
                self.json(200, {'accepted': True, 'pid': os.getpid()})
                threading.Thread(target=self.server.shutdown, name='cockpit-shutdown', daemon=True).start()
                return
            if route == '/api/control/pair':
                if not local:
                    raise ControlError('Tạo mã ghép nối trên máy tính', 403)
                self.json(200, CONTROL_AUTH.pairing())
            elif route == '/api/control/pair/approve':
                if not local:
                    raise ControlError('Cho phép thiết bị trên máy tính', 403)
                self.json(200, CONTROL_AUTH.approve_pair(body.get('request_id'), body.get('decision')))
            elif route == '/api/control/action':
                self.json(200, CONTROL.perform(ATTACHMENTS.prepare(body)))
            else:
                raise ControlError('Không tìm thấy đường dẫn', 404)
        except ControlError as exc:
            self.json(exc.status, {'error': safe_text(str(exc), 1000)})
        except (ValueError, UnicodeError):
            self.json(400, {'error': 'Yêu cầu không hợp lệ'})
        except Exception:
            self.json(500, {'error': 'Không thực hiện được; kiểm tra trạng thái phiên trước khi gửi lại'})

    def do_GET(self):
        url = urlsplit(self.path)
        try:
            if url.path in {'/api/android-update', DOWNLOAD_PATH}:
                # Public fixed binaries must work after app-to-browser links.
                # Private APIs keep their cross-site rejection unchanged.
                self.request_origin()
            else:
                self.control_context()
        except ControlError as exc:
            self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/thread-timers':
            try:
                _, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để xem hẹn giờ', 401)
                try:
                    query = parse_qs(url.query, max_num_fields=1, keep_blank_values=True)
                except ValueError:
                    raise ControlError('Định danh hội thoại không hợp lệ', 400) from None
                if set(query) != {'thread_id'} or len(query['thread_id']) != 1 or not ID_PATTERN.fullmatch(query['thread_id'][0]):
                    raise ControlError('Định danh hội thoại không hợp lệ', 400)
                thread_id = query['thread_id'][0]
                if not request_owner_metadata(thread_id):
                    self.json(404, {'error': 'Không tìm thấy hội thoại'})
                    return
                self.json(200, THREAD_TIMERS.snapshot(thread_id))
            except ControlError as error:
                self.json(error.status, {'error': str(error)})
            except OSError:
                self.json(503, {'error': 'Chưa đọc được hẹn giờ. Thử lại sau.'})
            return
        if url.path == '/api/control/agents':
            try:
                _, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để xem agent', 401)
                try:
                    query = parse_qs(url.query, max_num_fields=1, keep_blank_values=True)
                except ValueError:
                    raise ControlError('Định danh hội thoại không hợp lệ', 400) from None
                if set(query) != {'thread_id'} or len(query['thread_id']) != 1 or not ID_PATTERN.fullmatch(query['thread_id'][0]):
                    raise ControlError('Định danh hội thoại không hợp lệ', 400)
                with MONITOR.lock:
                    now = time.time()
                    rows = [session.summary(now, MONITOR.lock_ids) for session in MONITOR.files.values()
                            if session.id == query['thread_id'][0] or is_subagent_session(session)]
                result = AGENT_THREADS.snapshot(query['thread_id'][0], rows)
                self.json(200 if result is not None else 404, result if result is not None else {'error': 'Không tìm thấy hội thoại'})
            except ControlError as error:
                self.json(error.status, {'error': str(error)})
            except ValueError:
                self.json(503, {'error': 'Chưa đọc được đầy đủ danh sách agent. Thử lại sau.'})
            return
        if url.path in {'/api/android-update', DOWNLOAD_PATH}:
            # Public install artifacts, still bound to private peer/known Host.
            if url.query or url.fragment:
                self.json(400, {'available': False, 'error': 'Yêu cầu tải Android không hợp lệ'})
                return
            if url.path == '/api/android-update':
                metadata = ANDROID_UPDATES.metadata()
                self.json(200 if metadata['available'] else 404, metadata)
                return
            try:
                metadata, source = ANDROID_UPDATES.open_artifact()
            except AndroidUpdateUnavailable:
                self.json(404, {'available': False, 'error': 'Chưa có bản Android đã xác minh để tải.'})
                return
            with source:
                self.send_response(200)
                self.send_header('Content-Type', 'application/vnd.android.package-archive')
                self.send_header('Content-Length', str(metadata['size']))
                self.send_header('Content-Disposition', 'attachment; filename="' + APK_NAME + '"')
                self.send_header('Cache-Control', 'no-store')
                self.send_header('X-Content-Type-Options', 'nosniff')
                self.send_header('Referrer-Policy', 'no-referrer')
                try:
                    self.end_headers()
                    remaining = metadata['size']
                    while remaining:
                        chunk = source.read(min(64 * 1024, remaining))
                        if not chunk:
                            self.close_connection = True
                            break
                        self.wfile.write(chunk)
                        remaining -= len(chunk)
                except (ConnectionError, TimeoutError, OSError):
                    self.close_connection = True
            return
        if url.path == '/api/control/notification/status':
            try:
                local, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để điều khiển', 401)
                query = parse_qs(url.query, max_num_fields=2, keep_blank_values=True)
                if set(query) != {'thread_id', 'request_key'} or any(len(values) != 1 for values in query.values()):
                    raise ControlError('Mã yêu cầu không hợp lệ')
                self.json(200, NOTIFICATION_CONTROL.status(query['thread_id'][0], query['request_key'][0]))
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except ValueError:
                self.json(400, {'error': 'Mã yêu cầu không hợp lệ'})
            return
        if url.path == '/api/control/chat-message':
            try:
                _, token = self.control_context(write=bool(self.headers.get('Origin')))
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để đọc đầy đủ tin nhắn', 401)
                query = parse_qs(url.query, max_num_fields=3, keep_blank_values=True)
                if set(query) != {'thread_id', 'entry', 'history_version'} or any(len(value) != 1 for value in query.values()):
                    raise ValueError('Invalid message query')
                thread_id, version = query['thread_id'][0], query['history_version'][0]
                if (not ID_PATTERN.fullmatch(thread_id) or not re.fullmatch(r'[1-9][0-9]{0,15}', query['entry'][0])
                        or not re.fullmatch(r'[A-Za-z0-9_-]{1,80}', version)):
                    raise ValueError('Invalid message identity')
                result = MONITOR.chat_message(thread_id, int(query['entry'][0]), version)
                if result is None:
                    raise ControlError('Tin nhắn không còn trong lịch sử phiên', 404)
                self.json(200, result)
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except (OSError, ValueError, TypeError, RecursionError):
                self.json(404, {'error': 'Không đọc được đầy đủ tin nhắn'})
            return
        if url.path == '/api/control/call-image':
            try:
                _, token = self.control_context(write=bool(self.headers.get('Origin')))
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để xem ảnh trong lệnh', 401)
                query = parse_qs(url.query, max_num_fields=3, keep_blank_values=True)
                if set(query) != {'id', 'call_id', 'image'} or any(len(value) != 1 for value in query.values()):
                    raise ValueError('Invalid call image query')
                thread_id, call_id, image_id = query['id'][0], query['call_id'][0], query['image'][0]
                if not ID_PATTERN.fullmatch(thread_id) or not call_id or len(call_id) > 160 or not re.fullmatch(r'[0-9]{1,8}', image_id):
                    raise ValueError('Invalid call image identity')
                image = MONITOR.call_image(thread_id, call_id, int(image_id))
                if image is None:
                    raise ControlError('Ảnh trong lệnh không còn tải được', 404)
                mime, data = image
                self.send_body(200, data, mime, cache_control='private, no-store')
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except (OSError, ValueError, TypeError, RecursionError):
                self.json(404, {'error': 'Không đọc được ảnh trong lệnh'})
            return
        if url.path == '/api/control/chat-image':
            try:
                local, token = self.control_context()
                if not local and not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối điện thoại để xem ảnh', 401)
                query = parse_qs(url.query, max_num_fields=3, keep_blank_values=True)
                if set(query) != {'id', 'entry', 'image'} or any(len(value) != 1 for value in query.values()):
                    raise ValueError('Invalid image query')
                thread_id = query['id'][0]
                if not ID_PATTERN.fullmatch(thread_id):
                    raise ValueError('Invalid thread ID')
                image = MONITOR.chat_image(thread_id, int(query['entry'][0]), int(query['image'][0]))
                if image is None:
                    raise ControlError('Ảnh không còn trong lịch sử phiên', 404)
                mime, data = image
                self.send_body(200, data, mime, cache_control='private, max-age=300')
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except (OSError, ValueError, TypeError, RecursionError):
                self.json(404, {'error': 'Không đọc được ảnh đính kèm'})
            return
        if url.path == '/api/control/pet/preview':
            try:
                local, token = self.control_context(write=bool(self.headers.get('Origin')))
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để xem pet', 401)
                query = parse_qs(url.query, max_num_fields=1, keep_blank_values=True)
                if set(query) != {'id'} or len(query['id']) != 1:
                    raise ValueError('Invalid pet preview query')
                self.send_body(200, PET.preview(query['id'][0]), 'image/png')
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except (KeyError, OSError):
                self.json(404, {'error': 'Không tìm thấy pet'})
            except ValueError:
                self.json(400, {'error': 'Yêu cầu xem pet không hợp lệ'})
            return
        if url.path == '/api/control/pet/activity':
            try:
                local, token = self.control_context()
                if not local:
                    raise ControlError('Chỉ cửa sổ thú cưng cục bộ được đọc trạng thái', 403)
                value = PET.activity(self.headers.get('X-Cockpit-Pet', ''))
                if value is None:
                    raise ControlError('Kết nối thú cưng không hợp lệ', 401)
                self.json(200, value)
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/pet':
            try:
                local, token = self.control_context(write=bool(self.headers.get('Origin')))
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để xem thú cưng', 401)
                self.json(200, PET.snapshot())
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/desktop':
            try:
                local, token = self.control_context(write=bool(self.headers.get('Origin')))
                if not local or not CONTROL_AUTH.check(token):
                    raise ControlError('Thiết lập khởi động trên máy tính', 403)
                self.json(200, desktop_preferences().snapshot())
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/watchdog':
            try:
                local, token = self.control_context(write=bool(self.headers.get('Origin')))
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để xem tự tiếp tục.', 401)
                self.json(200, WATCHDOG.status())
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/updates':
            try:
                local, token = self.control_context(write=bool(self.headers.get('Origin')))
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để xem cập nhật', 401)
                query = parse_qs(url.query, max_num_fields=1)
                if set(query) - {'force'} or query.get('force', ['0'])[0] not in {'0', '1'}:
                    raise ValueError('Invalid update query')
                self.json(200, client_update_status(
                    UPDATES.status(force=query.get('force', ['0'])[0] == '1'),
                    self.headers.get('User-Agent', '')))
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except ValueError:
                self.json(400, {'error': 'Yêu cầu không hợp lệ'})
            return
        if url.path == '/api/connection-proof':
            try:
                query = parse_qs(url.query, max_num_fields=1)
                nonce = query.get('nonce', [''])[0]
                CONTROL_AUTH._pair_secret(nonce)
                origin = self.request_origin()
                identity = get_connection_identity()
                message = 'codex-cockpit-v1\n' + nonce + '\n' + identity['server_id'] + '\n' + origin
                proof = hmac.new(bytes.fromhex(identity['proof_secret']), message.encode('utf-8'), hashlib.sha256).hexdigest()
                self.json(200, {'server_id': identity['server_id'], 'origin': origin, 'proof': proof})
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except ValueError:
                self.json(400, {'error': 'Yêu cầu không hợp lệ'})
            return
        if url.path in {'/api/connection-info', '/api/control/connection-info', '/api/control/pair/requests'}:
            try:
                local, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để điều khiển', 401)
                if url.path == '/api/control/pair/requests':
                    if not local:
                        raise ControlError('Duyệt thiết bị trên máy tính', 403)
                    self.json(200, {'requests': CONTROL_AUTH.pending_pairs()})
                else:
                    self.json(200, get_connection_info())
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/external/capabilities':
            try:
                local, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để điều khiển', 401)
                query = parse_qs(url.query, max_num_fields=1)
                thread_id = query.get('thread_id', [''])[0]
                candidate = control_resume_candidate(thread_id)
                if candidate.get('eligible'):
                    self.json(200, {'thread_id': thread_id, 'transport': 'cockpit', 'can_send': True,
                                    'can_respond': True, 'reason': ''})
                    return
                self.json(200, EXTERNAL.capabilities(thread_id))
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/notification-preferences':
            try:
                local, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để đổi thông báo', 401)
                self.json(200, NOTIFICATION_PREFERENCES.snapshot() if local
                          else CONTROL_AUTH.get_notification_preferences(token))
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/status':
            try:
                local, token = self.control_context()
                csrf = CONTROL_AUTH.check(token)
                self.json(200, {'local': local, 'authenticated': bool(csrf), 'csrf': csrf,
                                **({'auth_persistence_error': CONTROL_AUTH.persistence_error} if local else {}),
                                'push_available': bool(csrf and not local and PUSH.available),
                                **({'push_diagnostics': PUSH.diagnostics()} if csrf and local else {})},
                          cookie=self._session_cookie(token) if csrf else None)
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/alerts':
            try:
                local, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để nhận thông báo', 401)
                if (not local and CONTROL_AUTH.is_paired(token)
                        and not CONTROL_AUTH.get_notification_preferences(token)['questions']):
                    self.json(200, {'alerts': []})
                    return
                core = CONTROL.snapshot(summary=True)
                shared = EXTERNAL.snapshot(summary=True)
                pending = {}
                for item in [*core.get('pending', []), *shared.get('pending', [])]:
                    if item.get('state') != 'pending' or not ID_PATTERN.fullmatch(item.get('thread_id', '')):
                        continue
                    key = item.get('key', '')
                    if re.fullmatch(r'[A-Za-z0-9_-]{1,128}', key):
                        pending[key] = item
                    if len(pending) == 48:
                        break
                if not pending:
                    self.json(200, {'alerts': []})
                    return
                ids = {item['thread_id'] for item in pending.values()}
                names = {item['id']: item.get('title') for item in [*core.get('threads', []), *shared.get('threads', [])]
                         if item['id'] in ids}
                with MONITOR.lock:
                    for session in MONITOR.files.values():
                        if session.id in ids and session.id not in names:
                            names[session.id] = session.title
                desktop = desktop_catalog(SESSION_ROOT.parent, tuple(sorted(ids)), int(time.time() // 3))
                alerts = []
                for key, item in pending.items():
                    thread_id = item['thread_id']
                    name = desktop.get(thread_id, {}).get('name') or names.get(thread_id) or 'Codex'
                    question = item.get('method') in {'item/tool/requestUserInput', 'mcpServer/elicitation/request'}
                    alerts.append({'id': key, 'thread_id': thread_id, 'title': safe_text(' '.join(name.split()), 100),
                                   'kind': 'question' if question else 'approval'})
                self.json(200, {'alerts': alerts})
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            return
        if url.path == '/api/control/state':
            try:
                local, token = self.control_context()
                if not CONTROL_AUTH.check(token):
                    raise ControlError('Cần ghép nối thiết bị để điều khiển', 401)
                query = parse_qs(url.query, max_num_fields=4)
                thread = query.get('thread_id', [''])[0]
                version = int(query.get('version', ['-1'])[0])
                candidate = None
                if ID_PATTERN.fullmatch(thread) and thread not in CONTROL.threads:
                    candidate = control_resume_candidate(thread)
                shared = EXTERNAL.snapshot(thread_id=thread, summary=query.get('summary', ['1'])[0] == '1')
                pending_ids = {item['thread_id'] for item in shared['pending']}
                with CONTROL.lock:
                    pending_ids.update(item['thread_id'] for item in CONTROL.pending.values())
                    owned = list(CONTROL.threads.values())
                    core_version = CONTROL.version
                    # Only typed metadata participates in this extra projection;
                    # no copying/rebuilding every owned message on an unchanged poll.
                    core_collaborators = {'threads': [{'id': item['id'], 'messages': [copy.deepcopy(message)
                        for message in item['messages']]}
                        for item in owned if item['id'] == thread and query.get('summary', ['1'])[0] != '1']}
                for item in [*shared['threads'], *core_collaborators['threads']]:
                    if item['id'] == thread and query.get('summary', ['1'])[0] != '1':
                        project_control_transcript(item)
                enrich_control_messages({'threads': [*shared['threads'], *core_collaborators['threads']]})
                hidden = hidden_control_probes([*owned, *shared['threads']], pending_ids)
                def combined_version(core):
                    return int(hashlib.sha256(json.dumps([core, shared, candidate, hidden, core_collaborators], sort_keys=True,
                                   separators=(',', ':')).encode()).hexdigest()[:12], 16)
                current_version = combined_version(core_version)
                if version == current_version:
                    value = {'version': current_version, 'unchanged': True}
                else:
                    value = CONTROL.snapshot(thread_id=thread, summary=query.get('summary', ['1'])[0] == '1')
                    projected = {item['id']: item['messages'] for item in core_collaborators['threads']}
                    for item in value.get('threads', ()):
                        if item['id'] in projected:
                            item['messages'] = projected[item['id']]
                    value['version'] = combined_version(value['version'])
                    existing = {item['id'] for item in value.get('threads', [])}
                    value['threads'].extend(item for item in shared['threads'] if item['id'] not in existing)
                    if hidden:
                        value['threads'] = [item for item in value['threads'] if item['id'] not in hidden]
                    value['pending'].extend(shared.get('pending', []))
                value['candidate'] = candidate
                value['notification_error'] = NOTIFIER.error
                if local:
                    waiting = [item for item in CONTROL_AUTH.pending_pairs() if item['state'] == 'pending']
                    value['pair_pending'] = len(waiting)
                    value['latest_pair_request'] = waiting[-1]['request_id'] if waiting else ''
                self.json(200, value)
            except ControlError as exc:
                self.json(exc.status, {'error': str(exc)})
            except ValueError:
                self.json(400, {'error': 'Tham số điều khiển không hợp lệ'})
            return
        if url.path == "/":
            self.send_body(200, (ROOT / "index.html").read_bytes(), "text/html; charset=utf-8")
            return
        if url.path in {'/form-fields.js', '/control.js', '/control.css', '/chat-controls.js', '/chat-controls.css', '/view-options.js', '/view-options.css', '/accounts.js', '/accounts.css', '/chat-filters.js', '/chat-filters.css', '/chat-shell.js', '/chat-shell.css', '/command-palette.js', '/command-palette.css', '/chat-search.js', '/chat-search.css'}:
            mime = 'application/javascript' if url.path.endswith('.js') else 'text/css'
            self.send_body(200, (ROOT / url.path[1:]).read_bytes(), mime + '; charset=utf-8')
            return
        if url.path in {"/monitor.svg", "/monitor.png", "/monitor.ico", "/favicon.ico"}:
            name = "monitor.ico" if url.path == "/favicon.ico" else url.path[1:]
            asset = ROOT / name
            mime = {".svg": "image/svg+xml", ".png": "image/png", ".ico": "image/x-icon"}[asset.suffix]
            self.send_body(200, asset.read_bytes(), mime)
            return
        if url.path not in {"/api/state", "/api/wall", "/api/session", "/api/requests", "/api/account-requests", "/api/history", "/api/chat-search", "/api/chat-search-context"}:
            self.json(404, {"error": "Không tìm thấy đường dẫn"})
            return
        local, token = self.control_context()
        if not local and not CONTROL_AUTH.check(token):
            self.json(401, {'error': 'Cần ghép nối thiết bị để đọc hội thoại'})
            return
        try:
            args = parse_qs(url.query, max_num_fields=12, keep_blank_values=True)
            window = args.get("window", ["2d"])[0]
            if window not in WINDOWS:
                raise ValueError("Khoảng thời gian không hợp lệ")
            if url.path in {'/api/chat-search', '/api/chat-search-context'}:
                allowed = {'id', 'q', 'offset', 'limit', 'through', 'client_id', 'request_seq'} if url.path == '/api/chat-search' else {'id', 'sequence', 'history_version'}
                if set(args) - allowed or any(len(values) != 1 for values in args.values()):
                    raise ValueError('Tham số tìm kiếm không hợp lệ')
                thread_id = args.get('id', [''])[0]
                if not ID_PATTERN.fullmatch(thread_id):
                    raise ValueError('Mã phiên không hợp lệ')
                if url.path == '/api/chat-search':
                    cancelled = SEARCH_REQUESTS.claim(thread_id, args.get('client_id', [None])[0],
                                                       int(args['request_seq'][0]) if 'request_seq' in args else None)
                    value = MONITOR.chat_search(thread_id, args.get('q', [''])[0],
                                                int(args.get('offset', ['0'])[0]), int(args.get('limit', ['30'])[0]),
                                                int(args['through'][0]) if 'through' in args else None, cancelled=cancelled)
                else:
                    value = MONITOR.chat_search_context(thread_id, int(args.get('sequence', ['0'])[0]), args.get('history_version', [''])[0])
                self.json(404 if value is None else 200, {'error': 'Không tìm thấy phiên'} if value is None else value)
                return
            if url.path == '/api/account-requests':
                if (set(args) - {'account_key', 'window', 'offset', 'limit'}
                        or any(len(values) != 1 for values in args.values())):
                    raise ValueError('Bộ lọc tài khoản không hợp lệ')
                value = MONITOR.account_requests(args.get('account_key', [''])[0], window,
                                                int(args.get('offset', ['0'])[0]),
                                                int(args.get('limit', ['50'])[0]))
                if value is None:
                    self.json(404, {'error': 'Không tìm thấy tài khoản'})
                else:
                    self.json(200, value)
                return
            if url.path == "/api/wall":
                show_all = args.get("all", ["0"])[0]
                if show_all not in {"0", "1"}:
                    raise ValueError("Giá trị all phải là 0 hoặc 1")
                ids = args.get("ids", [None])[0]
                if ids is not None:
                    ids = ids.split(",") if ids else []
                    if len(ids) > 60 or any(i != "unknown" and not ID_PATTERN.fullmatch(i) for i in ids):
                        raise ValueError("Danh sách tối đa 60 mã phiên hợp lệ")
                    ids = set(ids)
                value = MONITOR.wall(window, show_all == "1", ids)
            elif url.path == "/api/state":
                feeds = args.get("feeds", ["brief"])[0]
                source = args.get("source", ["all"])[0]
                if feeds not in {"brief", "full", "none"} or source not in {"all", "cli", "desktop"}:
                    raise ValueError("Tùy chọn dữ liệu không hợp lệ")
                feed_ids = args.get("feed_ids", [None])[0]
                if feed_ids is not None:
                    feed_ids = feed_ids.split(",") if feed_ids else []
                    if len(feed_ids) > 60 or any(i != "unknown" and not ID_PATTERN.fullmatch(i) for i in feed_ids):
                        raise ValueError("Danh sách tối đa 60 mã phiên hợp lệ")
                    feed_ids = set(feed_ids)
                value = MONITOR.state(window, args.get("q", [""])[0][:300].casefold(),
                                      args.get("running", ["0"])[0] == "1",
                                      feeds_full=feeds == "full", feed_ids=feed_ids, source=source, feeds_none=feeds == "none")
            else:
                session_id = args.get("id", [""])[0]
                if session_id != "unknown" and not ID_PATTERN.fullmatch(session_id):
                    raise ValueError("Mã phiên không hợp lệ")
                offset = max(0, int(args.get("offset", ["0"])[0]))
                limit = max(1, min(200, int(args.get("limit", ["100"])[0])))
                full_call = args.get("call_id", [None])[0]
                if full_call is not None and (not full_call or len(full_call) > 160):
                    raise ValueError("Mã công cụ không hợp lệ")
                if url.path == "/api/history":
                    before = args.get("before", [None])[0]
                    value = MONITOR.history_page(session_id, None if before is None else max(0, int(before)))
                else:
                    recent = max(1, min(MAX_ENTRIES, int(args.get('recent', [str(MAX_ENTRIES)])[0])))
                    value = MONITOR.detail(session_id, window, offset, limit, url.path == "/api/requests", full_call, recent,
                                           entries_only=args.get('transcript', [''])[0] == 'entries')
                if value is None:
                    self.json(404, {"error": "Không tìm thấy phiên trong khoảng đã chọn"})
                    return
            self.json(200, value)
        except ControlError as exc:
            self.json(exc.status, {"error": safe_text(str(exc), 200)})
        except ValueError as exc:
            self.json(400, {"error": safe_text(str(exc), 200)})
        except Exception:
            self.json(500, {"error": "Không đọc được dữ liệu; hãy thử lại sau"})


def selftest():
    started = time.perf_counter()
    state = MONITOR.state("today", "", False, full=True)
    joined = sum(s["local"] and s["requests"] > 0 for s in state["sessions"])
    print("Sessions parsed today:", state["parsed_sessions"])
    print("Cockdex requests last 24h:", state["stats"]["24h"]["requests"])
    print("Threads joined:", joined)
    print("3 most recent sessions:")
    labels = {"running": "đang chạy", "idle": "chờ lệnh", "done": "xong", "stopped": "dừng", "unknown": "không rõ phiên", "loading": "đang đọc log"}
    for item in state["sessions"][:3]:
        print(json.dumps({"id": item["id"], "title": item["title"], "status": labels[item["status"]], "accounts": item["accounts"]}, ensure_ascii=False))
    for warning in state["warnings"]:
        print("WARNING:", warning)
    elapsed = time.perf_counter() - started
    print("Elapsed: %.3f s" % elapsed)
    return 1 if state["warnings"] or elapsed >= 10 else 0


def claim_server_instance(port):
    """Keep one backend per user/port, including simultaneous launcher starts."""
    if os.name != "nt":
        return True
    import msvcrt
    folder = DATA_FOLDER
    folder.mkdir(parents=True, exist_ok=True)
    guard = (folder / ("server-" + str(port) + ".lock")).open("a+b")
    try:
        guard.seek(0)
        msvcrt.locking(guard.fileno(), msvcrt.LK_NBLCK, 1)
    except OSError:
        guard.close()
        return None
    return guard


def main():
    global get_connection_info
    parser = argparse.ArgumentParser(description="Cockdex")
    parser.add_argument("--port", type=int, default=8765)
    parser.add_argument('--host', choices=['127.0.0.1', '0.0.0.0'], default='0.0.0.0')
    parser.add_argument('--no-discovery', action='store_true')
    parser.add_argument("--selftest", action="store_true")
    args = parser.parse_args()
    if hasattr(__import__("sys").stdout, "reconfigure"):
        __import__("sys").stdout.reconfigure(encoding="utf-8")
    if args.selftest:
        return selftest()
    if not 1 <= args.port <= 65535:
        parser.error("Cổng phải nằm trong khoảng 1–65535")
    instance_guard = claim_server_instance(args.port)
    if instance_guard is None:
        return 0
    from network import ServerBindings
    from discovery import get_private_ipv4s
    bindings = ServerBindings(Handler, args.port, get_private_ipv4s if args.host != '127.0.0.1' else lambda: [])
    bindings.refresh()
    advertiser = None
    try:
        from discovery import DiscoveryAdvertiser, connection_info
        identity = get_connection_identity()
        get_connection_info = lambda: {**identity, **connection_info(args.port, REMOTE_PROXY_HOSTS, server_id=identity['server_id'], addresses=bindings.addresses())}
        if args.host != '127.0.0.1' and args.port == 8765 and not args.no_discovery:
            advertiser = DiscoveryAdvertiser(CONTROL_FOLDER, args.port, REMOTE_PROXY_HOSTS, server_id=identity['server_id'], on_addresses_changed=bindings.refresh, address_provider=bindings.addresses)
    except (ImportError, OSError, RuntimeError):
        # Local operation remains available when multicast is unavailable.
        advertiser = None
    with bindings.primary as server:
        if advertiser:
            advertiser.start()
        MONITOR.start()
        EXTERNAL.start()
        WATCHDOG.start()
        SUBAGENT_RECOVERY.start()
        PET.attach(args.port)
        if __import__("sys").stdout:
            print("Cockdex: http://127.0.0.1:%d" % args.port, flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass
        finally:
            WATCHDOG.stop()
            SUBAGENT_RECOVERY.stop()
            PET.stop()
            PERMISSION_HOOK.close()
            HUMAN_INPUT.close()
            if advertiser:
                advertiser.stop()
            bindings.close()
            EXTERNAL.close()
            CONTROL.close()
            NOTIFIER.close()
            MONITOR.stop()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

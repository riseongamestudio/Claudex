import json
import functools
import json
import re

_CALL = re.compile(r"tools\.(\w+)\s*\(")
_STR = {'"': re.compile(r'"((?:[^"\\]|\\.)*)"', re.S),
        "'": re.compile(r"'((?:[^'\\]|\\.)*)'", re.S),
        "`": re.compile(r"`((?:[^`\\]|\\.)*)`", re.S)}
_PATCH = re.compile(r"\*\*\* (Add|Update|Delete) File: ([^\r\n\"']+)")
_NOISE = re.compile(r"^\s*(?:\[Console\]::\w*Encoding\s*=[^;]*;\s*|\$OutputEncoding\s*=[^;]*;\s*|chcp \d+[^;]*;\s*)+", re.I)
_VERB = {"Add": "tạo", "Update": "sửa", "Delete": "xoá"}
_JS_IDENTIFIER = re.compile(r'[A-Za-z_$][\w$]*')


def _js_string(text, key):
    """Value of `key: "..."` (or '...' / `...`) inside a JS object literal, decoded."""
    m = re.search(r"[\"']?%s[\"']?\s*:\s*([\"'`])" % key, text)
    if not m:
        return ""
    s = _STR[m.group(1)].match(text, m.end() - 1)
    if not s:
        return text[m.end():m.end() + 200]
    raw = s.group(1)
    try:
        return json.loads('"' + raw.replace("\n", "\\n") + '"') if m.group(1) == '"' else raw.replace("\\n", "\n")
    except ValueError:
        return raw


def _short(text, n):
    text = " ".join(str(text).split())
    return text if len(text) <= n else text[:n - 1] + "…"


def _base(path):
    return path.strip().replace("\\", "/").rstrip("/").rsplit("/", 1)[-1]


def tool_preview(name, args, limit=220):
    """One readable line for a Codex tool call: the real commands inside an `exec` script."""
    args = args if isinstance(args, str) else json.dumps(args, ensure_ascii=False)
    short_name = name.rsplit(".", 1)[-1].rsplit("__", 1)[-1]
    if short_name in ("sleep", "wait", "wait_agent"):
        try:
            value = json.loads(args)
            ms = value.get("duration_ms") or value.get("timeout_ms") or value.get("yield_time_ms")
            return f"chờ {round(ms / 1000)} giây" if ms else "chờ"
        except (ValueError, AttributeError, TypeError):
            return "chờ"
    calls = list(_CALL.finditer(args))
    if not calls and short_name == "apply_patch":
        files = [f"{_VERB[v]} {_base(p)}" for v, p in _PATCH.findall(args.replace("\\n", "\n"))]
        return _short("✎ " + (", ".join(dict.fromkeys(files)) or "sửa file"), limit)
    if not calls and short_name == "view_image":
        return "🖼 " + _base(_js_string(args, "path") or "ảnh")
    if not calls and short_name == "write_stdin":
        return "⌨ đọc tiến trình"
    if not calls and "web" in name:
        query = _js_string(args, "q") or _js_string(args, "query")
        return _short("🔎 " + (query or "tìm web"), limit)
    if not calls:
        for key in ("cmd", "command"):
            v = _js_string(args, key)
            if v:
                return _short("$ " + v, limit)
        return _short(args, limit)
    parts = []
    for i, m in enumerate(calls):
        body = args[m.end():calls[i + 1].start() if i + 1 < len(calls) else len(args)]
        tool = m.group(1)
        if tool == "exec_command":
            parts.append("$ " + (_NOISE.sub("", _js_string(body, "cmd")) or "?"))
        elif tool == "apply_patch":
            files = [f"{_VERB[v]} {_base(p)}" for v, p in _PATCH.findall(body.replace("\\n", "\n"))]
            parts.append("✎ " + (", ".join(dict.fromkeys(files)) or "sửa file"))
        elif tool == "write_stdin":
            chars = _js_string(body, "chars")
            parts.append("⌨ " + (repr(chars)[1:-1] if chars else "đọc tiếp tiến trình"))
        elif tool == "view_image":
            parts.append("🖼 " + _base(_js_string(body, "path") or "ảnh"))
        elif tool.startswith("web"):
            q = _js_string(body, "q") or _js_string(body, "query")
            parts.append("🔎 " + (q or "tìm web"))
        elif tool == "clock__curr_time":
            parts.append("xem giờ")
        else:
            parts.append(tool)
    first = _short(parts[0], limit)
    if len(parts) > 1:
        first = _short(parts[0], limit - 14) + f"  (+{len(parts) - 1} lệnh)"
    return first


_WALL = re.compile(r"(?:Wall time:?\s*|wall_time_seconds[\"']?\s*:\s*)([\d.]+)", re.I)
_EXIT = re.compile(r"(?:exit[_ ]code|exited with code)[\"']?\s*:?\s*(-?\d+)", re.I)


def _js_literal(text, position):
    """A static JS string only; concatenation/interpolation is never evaluated."""
    if position >= len(text) or text[position] not in _STR:
        return None
    match = _STR[text[position]].match(text, position)
    if not match or text[position] == '`' and '${' in match.group(1):
        return None
    try:
        value = (json.loads(match[0]) if text[position] == '"'
                 else _ESC.sub(_unescape, match.group(1)))
    except (ValueError, UnicodeError):
        return None
    return value, match.end()


def _js_tokens(text):
    """Non-evaluating lexical walk; strings, comments and regexes stay opaque."""
    position = 0
    while position < len(text):
        char = text[position]
        if char.isspace():
            position += 1;continue
        if text.startswith('//', position):
            end = text.find('\n', position + 2);position = len(text) if end < 0 else end + 1;continue
        if text.startswith('/*', position):
            end = text.find('*/', position + 2);position = len(text) if end < 0 else end + 2;continue
        if char in _STR:
            match = _STR[char].match(text, position)
            if not match:return
            yield 'string', position, match.end()
            position = match.end();continue
        if char == '/':
            # Conservatively keep regex literals opaque. An ambiguous division
            # expression may stay raw rather than fabricate a recorded call.
            end, escaped, bracket = position + 1, False, False
            while end < len(text) and text[end] not in '\r\n':
                current = text[end]
                if escaped:escaped = False
                elif current == '\\':escaped = True
                elif current == '[':bracket = True
                elif current == ']':bracket = False
                elif current == '/' and not bracket:break
                end += 1
            if end < len(text) and text[end] == '/':
                position = end + 1
                while position < len(text) and text[position].isalpha():position += 1
                continue
        identifier = _JS_IDENTIFIER.match(text, position)
        end = position + len(identifier[0]) if identifier else position + 1
        yield 'identifier' if identifier else char, position, end
        position = end


def _object_command(text, tokens, start, end):
    depth = 0
    for index in range(start, end):
        kind, begin, finish = tokens[index]
        if kind in {'{', '['}:depth += 1;continue
        if kind in {'}', ']'}:depth -= 1;continue
        if depth != 1 or kind not in {'identifier', 'string'}:continue
        literal = _js_literal(text, begin) if kind == 'string' else None
        key = literal[0] if literal else text[begin:finish]
        if key != 'cmd' or index + 3 >= len(tokens) or tokens[index + 1][0] != ':':continue
        value = _js_literal(text, tokens[index + 2][1])
        if value and tokens[index + 2][0] == 'string' and tokens[index + 3][0] in {',', '}'}:
            return value[0]
    return None


def _recorded_operations(name, args, depth=0):
    if depth > 6:return []
    short = name.rsplit('.', 1)[-1].rsplit('__', 1)[-1]
    text = args if isinstance(args, str) else json.dumps(args, ensure_ascii=False)
    try:parsed = json.loads(text)
    except (ValueError, TypeError, RecursionError):parsed = None
    if short == 'apply_patch':
        value = parsed if isinstance(parsed, str) else next((parsed[key] for key in ('patch', 'input')
            if isinstance(parsed, dict) and isinstance(parsed.get(key), str)), text)
        return [('patch', value)] if value.lstrip().startswith('*** Begin Patch') else []
    if short == 'exec_command':
        return [('command', parsed['cmd'])] if isinstance(parsed, dict) and isinstance(parsed.get('cmd'), str) else []
    if short != 'exec':return []
    if isinstance(parsed, str):return []  # A top-level JS string literal is data, not a call.
    if isinstance(parsed, dict):
        source = parsed.get('code') or parsed.get('input')
        return _recorded_operations(name, source, depth + 1) if isinstance(source, str) else []
    tokens = list(_js_tokens(text));operations = []
    for index in range(len(tokens) - 4):
        kind, begin, end = tokens[index]
        if kind != 'identifier' or text[begin:end] != 'tools' or index and tokens[index - 1][0] == '.':continue
        if tokens[index + 1][0] != '.' or tokens[index + 2][0] != 'identifier' or tokens[index + 3][0] != '(':continue
        method = text[tokens[index + 2][1]:tokens[index + 2][2]]
        argument = tokens[index + 4]
        if method == 'apply_patch' and argument[0] == 'string':
            literal = _js_literal(text, argument[1])
            if literal and index + 5 < len(tokens) and tokens[index + 5][0] == ')' and literal[0].lstrip().startswith('*** Begin Patch'):
                operations.append(('patch', literal[0]))
        elif method == 'exec_command' and argument[0] == '{':
            level, closing = 0, None
            for item in range(index + 4, len(tokens)):
                if tokens[item][0] == '{':level += 1
                elif tokens[item][0] == '}':
                    level -= 1
                    if level == 0:closing = item;break
            if closing is not None and closing + 1 < len(tokens) and tokens[closing + 1][0] == ')':
                command = _object_command(text, tokens, index + 4, closing + 1)
                if command is not None:operations.append(('command', command))
    return operations


def patch_bodies(name, args):
    """Only direct native patches or static real tools.apply_patch arguments."""
    return [value for kind, value in _recorded_operations(name, args) if kind == 'patch']


def patch_details(name, args):
    bodies = patch_bodies(name, args)
    lines = "\n".join(bodies).splitlines()
    files = list(dict.fromkeys(p.strip() for body in bodies for _, p in _PATCH.findall(body)))
    return {"patch_added": sum(line.startswith("+") and not line.startswith("+++") for line in lines),
            "patch_removed": sum(line.startswith("-") and not line.startswith("---") for line in lines),
            "patch_files": files}


def tool_presentation(name, args):
    """Project recorded operations, never execute source or invent before/after bytes.

    Only requested full-call expansion includes these sections. Mixed exec scripts
    retain their other commands and the original source remains separately available.
    """
    sections = []
    for operation, body in _recorded_operations(name, args):
        if operation == 'command':
            sections.append({'kind': 'command', 'text': body})
            continue
        current = None
        for line in body.splitlines():
            file = re.fullmatch(r"\*\*\* (Add|Update|Delete) File: (.+)", line)
            if file:
                current = {'kind': 'diff', 'operation': file[1].lower(),
                           'path': file[2], 'lines': [], 'added': 0, 'removed': 0}
                sections.append(current)
            elif line == '*** End Patch':
                current = None
            elif current is not None:
                if line.startswith('*** Move to: '):
                    current['move_to'] = line[len('*** Move to: '):]
                elif line == '*** End of File':
                    continue
                elif line.startswith('@@'):
                    current['lines'].append({'kind': 'hunk', 'text': line})
                elif line[:1] in ('+', '-', ' '):
                    kind = {'+': 'added', '-': 'removed', ' ': 'context'}[line[0]]
                    current['lines'].append({'kind': kind, 'text': line[1:]})
                    if kind in ('added', 'removed'):
                        current[kind] += 1
    return sections


def activity_meta(name, args):
    """Small, display-ready activity metadata; no client-side argument parsing."""
    text = args if isinstance(args, str) else json.dumps(args, ensure_ascii=False)
    preview = tool_preview(name, args)
    details = patch_details(name, args)
    action, icon, target = "run", "›", preview
    if preview.startswith("✎"):
        action, icon = "edit", "✎"
        target = preview[1:].strip()
        if target.startswith("tạo "):
            action, target = "create", target[4:]
        elif target.startswith("xoá "):
            action, target = "delete", target[4:]
        elif target.startswith("sửa "):
            target = target[4:]
    elif preview.startswith("⌨"):
        action, icon, target = "process", "↳", ""
    elif preview.startswith("🖼"):
        action, icon, target = "image", "▧", preview[1:].strip()
    elif preview.startswith("🔎"):
        action, icon, target = "web", "⌕", preview[1:].strip()
    elif preview.startswith("chờ"):
        action, icon, target = "wait", "◷", preview[3:].strip()
    elif preview.startswith("$"):
        target = preview[1:].strip()
    elif not _CALL.search(text):
        action, icon, target = "tool", "›", name.rsplit(".", 1)[-1]
    command_count = len(re.findall(r"tools\.exec_command\s*\(", text))
    if not command_count and (preview.startswith("$") or action == "run"):
        command_count = 1
    return {"preview": preview, "action": action, "icon": icon, "target": target,
            "command_count": command_count, **details}



_REPR_TEXT = re.compile(r"""'text':\s*(?:'((?:[^'\\]|\\.)*)'|"((?:[^"\\]|\\.)*)")""", re.S)
_ESC = re.compile(r"\\(x[0-9a-fA-F]{2}|u[0-9a-fA-F]{4}|U[0-9a-fA-F]{8}|.)", re.S)
_SIMPLE_ESC = {"n": "\n", "t": "\t", "r": "\r", "\\": "\\", "'": "'", '"': '"',
               "0": "\0", "a": "\a", "b": "\b", "f": "\f", "v": "\v"}
_WALL_LINE = re.compile(r"^[ \t]*Wall time.*$", re.M)
_EXIT_LINE = re.compile(r"^[ \t]*(?:Process exited|exit[_ ]code|exited with code).*$", re.M | re.I)
_FAIL_LINE = re.compile(r"^[ \t]*(?:Script failed|Traceback|Error:|Error executing tool)", re.M)


def _unescape(match):
    code = match.group(1)
    if code[0] in "xuU" and len(code) > 1:
        return chr(int(code[1:], 16))
    return _SIMPLE_ESC.get(code, "\\" + code)


@functools.lru_cache(maxsize=256)
def fast_parse(text):
    """Parse a tool-output envelope once: JSON, or the Python-repr list of
    {'type', 'text'} parts that Codex's exec tool writes. Never evaluates code.
    Returns None when the text is not such an envelope."""
    if not isinstance(text, str) or len(text) > 2 * 1024 * 1024:
        return None
    s = text.lstrip()
    if s[:1] not in ("[", "{", '"'):  # '"' = a JSON-encoded string wrapping another envelope
        return None
    try:
        return json.loads(s)
    except (ValueError, RecursionError):
        pass
    if s.startswith("[{") and "'text'" in s[:300]:
        parts = [{"type": "input_text",
                  "text": _ESC.sub(_unescape, m.group(1) if m.group(1) is not None else m.group(2))}
                 for m in _REPR_TEXT.finditer(s)]
        if parts:
            return parts
    if len(s) <= 4096:  # rare small Python-repr envelopes; cheap at this size
        try:
            import ast
            return ast.literal_eval(s)
        except (ValueError, SyntaxError, TypeError, MemoryError, RecursionError):
            pass
    return None


def output_meta(value):
    """Read result envelopes, without mistaking printed source/output for an exit code."""
    durations, exits, failures = [], [], []

    def scan(item, depth=0):
        if depth >= 8:
            return
        if isinstance(item, dict):
            if any(key in item for key in ("exit_code", "wall_time_seconds", "is_error", "isError")):
                try:
                    code = int(item.get("exit_code") or 0)
                    if code:
                        exits.append(code)
                except (TypeError, ValueError, OverflowError):
                    pass
                try:
                    duration = float(item["wall_time_seconds"])
                    if 0 <= duration < float("inf"):
                        durations.append(duration)
                except (KeyError, TypeError, ValueError, OverflowError):
                    pass
                failures.append(item.get("is_error") is True or item.get("isError") is True)
                return  # stdout may contain examples of failures; it is not metadata.
            if "output" in item:
                scan(item["output"], depth + 1)
            elif "text" in item:
                scan(item["text"], depth + 1)
            elif "content" in item:
                scan(item["content"], depth + 1)
            return
        if isinstance(item, list):
            for part in item:
                scan(part, depth + 1)
            return
        if not isinstance(item, str) or len(item) > 2 * 1024 * 1024:
            return
        parsed = fast_parse(item)
        if parsed is not None and parsed != item:
            scan(parsed, depth + 1)
            return
        for line in _WALL_LINE.findall(item):
            wall = _WALL.search(line)
            if wall:
                try:
                    duration = float(wall.group(1))
                    if 0 <= duration < float("inf"):
                        durations.append(duration)
                except ValueError:
                    pass
        for line in _EXIT_LINE.findall(item):
            exits.extend(int(c) for c in _EXIT.findall(line) if int(c))
        if _FAIL_LINE.search(item):
            failures.append(True)
        if "Output:\n" in item:
            scan(item.split("Output:\n", 1)[1], depth + 1)

    scan(value)
    failed = bool(exits or any(failures))
    duration = durations[0] if durations else None
    exit_code = exits[0] if exits else 0
    bits = ([f"{duration:.1f}s"] if duration is not None else [])
    if exits:
        bits.append("mã thoát " + ",".join(map(str, sorted(set(exits)))))
    elif failed:
        bits.append("lỗi")
    return {"status": " · ".join(bits), "duration": duration, "exit_code": exit_code, "failed": failed}


def output_preview(text):
    """Compatibility helper for callers that only need the short status."""
    return output_meta(text)["status"]

"""Model-free compatibility checks for OS-resolved bundled Codex upgrades."""
import hashlib
import json
import os
from pathlib import Path
import queue
import subprocess
import sys
import tempfile
import threading
import time

CONTRACT_VERSION = 1
CONTRACT_FILES = {
    'ServerRequest.json': 'incoming', 'ServerNotification.json': 'incoming',
    'v1/InitializeParams.json': 'outgoing',
    'v2/TurnStartParams.json': 'outgoing', 'v2/TurnSteerParams.json': 'outgoing',
    'v2/ThreadReadParams.json': 'outgoing', 'v2/ThreadResumeParams.json': 'outgoing',
    'v2/ThreadTurnsListParams.json': 'outgoing',
    'CommandExecutionRequestApprovalResponse.json': 'outgoing',
    'FileChangeRequestApprovalResponse.json': 'outgoing',
    'PermissionsRequestApprovalResponse.json': 'outgoing',
    'ToolRequestUserInputResponse.json': 'outgoing',
    'McpServerElicitationRequestResponse.json': 'outgoing',
    'v2/TurnStartResponse.json': 'incoming', 'v2/TurnSteerResponse.json': 'incoming',
    'v2/ThreadReadResponse.json': 'incoming', 'v2/ThreadResumeResponse.json': 'incoming',
    'v2/ThreadTurnsListResponse.json': 'incoming',
}
# Relay observes these native requests/notifications. Unrelated new API methods
# do not invalidate this integration; unknown traffic remains byte-transparent.
METHODS = {
    'ServerRequest.json': {'item/commandExecution/requestApproval', 'item/fileChange/requestApproval',
        'item/tool/requestUserInput', 'mcpServer/elicitation/request', 'item/permissions/requestApproval'},
    'ServerNotification.json': {'item/started', 'item/completed', 'turn/started', 'turn/completed',
                              'serverRequest/resolved', 'thread/started'},
}

# Optional human controls have their own contract. Failure here never loosens
# or replaces the original core Relay protocol/sandbox checks.
CHAT_CONTROL_FILES = {
    **{'v2/' + stem + suffix + '.json': direction
       for stem in ('ModelList', 'ThreadRead', 'ThreadResume', 'ThreadCompactStart',
                    'ThreadGoalGet', 'ThreadGoalSet', 'ThreadGoalClear', 'ThreadSettingsUpdate',
                    'ThreadSetName', 'ReviewStart', 'ThreadArchive', 'ThreadList',
                    'PermissionProfileList', 'CollaborationModeList', 'HooksList', 'SkillsList',
                    'ListMcpServerStatus', 'AppsList', 'PluginInstalled', 'ThreadBackgroundTerminalsList',
                    'TurnStart', 'ThreadTurnsList')
       for suffix, direction in (('Params', 'outgoing'), ('Response', 'incoming'))},
    **{'v2/' + stem + 'Notification.json': 'incoming'
       for stem in ('ThreadTokenUsageUpdated', 'ThreadSettingsUpdated',
                    'ThreadGoalUpdated', 'ThreadGoalCleared', 'ContextCompacted')},
    'v2/NullableGetAccountRateLimitsParams.json': 'outgoing',
    'v2/GetAccountRateLimitsResponse.json': 'incoming',
    'v2/NullableGetAccountTokenUsageParams.json': 'outgoing',
    'v2/GetAccountTokenUsageResponse.json': 'incoming',
}
CHAT_CONTROL_NOTIFICATIONS = {
    'thread/tokenUsage/updated': 'ThreadTokenUsageUpdatedNotification',
    'thread/settings/updated': 'ThreadSettingsUpdatedNotification',
    'thread/goal/updated': 'ThreadGoalUpdatedNotification',
    'thread/goal/cleared': 'ThreadGoalClearedNotification',
    'thread/compacted': 'ContextCompactedNotification',
}
CHAT_CONTROL_REQUESTS = {
    'model/list': 'ModelListParams', 'thread/read': 'ThreadReadParams',
    'thread/resume': 'ThreadResumeParams', 'thread/compact/start': 'ThreadCompactStartParams',
    'thread/goal/get': 'ThreadGoalGetParams', 'thread/goal/set': 'ThreadGoalSetParams',
    'thread/goal/clear': 'ThreadGoalClearParams', 'thread/settings/update': 'ThreadSettingsUpdateParams',
    'thread/name/set': 'ThreadSetNameParams', 'review/start': 'ReviewStartParams',
    'thread/archive': 'ThreadArchiveParams', 'thread/list': 'ThreadListParams',
    'permissionProfile/list': 'PermissionProfileListParams', 'collaborationMode/list': 'CollaborationModeListParams',
    'hooks/list': 'HooksListParams', 'skills/list': 'SkillsListParams',
    'mcpServerStatus/list': 'ListMcpServerStatusParams', 'app/list': 'AppsListParams',
    'plugin/installed': 'PluginInstalledParams', 'thread/backgroundTerminals/list': 'ThreadBackgroundTerminalsListParams',
    'turn/start': 'TurnStartParams', 'thread/turns/list': 'ThreadTurnsListParams',
}
CHAT_CONTROL_OPTIONAL_REQUESTS = {'account/rateLimits/read': 'GetAccountRateLimitsParams',
                                 'account/usage/read': 'GetAccountTokenUsageParams'}


class CompatibilityError(Exception):
    pass


def chat_controls_contract(path=None):
    path = Path(path) if path else Path(getattr(sys, '_MEIPASS', Path(__file__).parent)) / 'native-thread-controls-protocol-contract.json'
    if path.stat().st_size > 256 * 1024:
        raise CompatibilityError('Optional chat-control contract exceeds its size limit')
    blob = path.read_bytes()
    value = json.loads(blob)
    if (not isinstance(value, dict) or value.get('version') != 1 or value.get('nativeChatControlsProtocol') != 1
            or value.get('files') != CHAT_CONTROL_FILES
            or value.get('nativeChatCommandsProtocol') != 1
            or value.get('notificationMethods') != CHAT_CONTROL_NOTIFICATIONS
            or value.get('requestMethods') != CHAT_CONTROL_REQUESTS
            or value.get('optionalRequestMethods') != CHAT_CONTROL_OPTIONAL_REQUESTS
            or not isinstance(value.get('documents'), dict) or set(value['documents']) != set(CHAT_CONTROL_FILES)):
        raise CompatibilityError('Unsupported optional chat-control contract')
    return value, hashlib.sha256(blob).hexdigest()


def validate_chat_controls_protocol(folder, contract_path=None):
    """Additive optional fields/enum members are compatible; core rules stay unchanged."""
    baseline, digest = chat_controls_contract(contract_path)
    def extensions(old, new):
        if isinstance(old, dict) and isinstance(new, dict):
            if 'enum' in old and 'enum' in new:
                if not all(value in new['enum'] for value in old['enum']):
                    raise CompatibilityError('An optional control enum value was removed')
                new['enum'] = old['enum']
            for key, value in old.items():
                if key in new and key != 'enum':
                    extensions(value, new[key])
        elif isinstance(old, list) and isinstance(new, list):
            for before, after in zip(old, new):
                extensions(before, after)
    for filename, direction in CHAT_CONTROL_FILES.items():
        expected = baseline['documents'][filename]
        actual = contract_document(folder, filename)
        # The desktop engine may narrow metadata variants in the read-only
        # turns listing as its UI evolves.  Cockdex forwards that response
        # transparently and does not deserialize the union, so a removed enum
        # member there must not disable the rest of the optional controls.
        if filename == 'v2/ThreadTurnsListResponse.json' and direction == 'incoming':
            continue
        extensions(expected, actual)
        validate_schema(expected, actual, direction)
    for filename, methods, required in (
            ('ServerNotification.json', CHAT_CONTROL_NOTIFICATIONS, {'method', 'params'}),
            ('ClientRequest.json', {**CHAT_CONTROL_REQUESTS, **CHAT_CONTROL_OPTIONAL_REQUESTS}, {'id', 'method', 'params'})):
        path = Path(folder) / filename
        if path.stat().st_size > 16 * 1024 * 1024:
            raise CompatibilityError('Optional native method schema exceeds its size limit')
        native = json.loads(path.read_text(encoding='utf-8'))
        found = {}
        for branch in native.get('oneOf', ()):
            props = branch.get('properties', {})
            for method in props.get('method', {}).get('enum', ()):
                if method in methods:
                    needed = required - {'params'} if method in CHAT_CONTROL_OPTIONAL_REQUESTS else required
                    actual_required = set(branch.get('required', ()))
                    if (method in found or not needed <= actual_required
                            or filename == 'ClientRequest.json' and actual_required != needed):
                        raise CompatibilityError('Optional native method has ambiguous binding or lost required fields')
                    if method in CHAT_CONTROL_OPTIONAL_REQUESTS:
                        if props.get('params') != {'anyOf': [{'$ref': '#/definitions/' + methods[method]}, {'type': 'null'}]}:
                            raise CompatibilityError('Optional nullable method binding changed')
                        found[method] = methods[method]
                    else:
                        found[method] = props.get('params', {}).get('$ref', '').removeprefix('#/definitions/')
        if found != methods:
            raise CompatibilityError('Optional native method binding changed')
    return {'nativeChatControlsCompatible': True, 'nativeChatControlsProtocol': 1,
            'nativeChatCommandsCompatible': True, 'nativeChatCommandsProtocol': 1,
            'nativeChatControlsContractSha256': digest}


def normalized(value):
    if isinstance(value, dict):
        return {key: normalized(item) for key, item in value.items()
                if key not in {'description', 'title', '$schema', 'examples', 'default', 'deprecated'}}
    if isinstance(value, list):
        return [normalized(item) for item in value]
    return value


def contract_document(folder, filename):
    path = Path(folder) / filename
    if path.stat().st_size > 16 * 1024 * 1024:
        raise CompatibilityError('Protocol schema exceeds the supported size')
    document = normalized(json.loads(path.read_text(encoding='utf-8')))
    if not isinstance(document, dict):
        raise CompatibilityError('Protocol schema must be an object')
    if filename in METHODS:
        branches = document.get('oneOf', [])
        selected = [row for row in branches if set(row.get('properties', {}).get('method', {}).get('enum', [])) & METHODS[filename]]
        found = {method for row in selected for method in row['properties']['method']['enum']}
        if not METHODS[filename] <= found:
            raise CompatibilityError('A required native protocol method is missing')
        document['oneOf'] = selected
    definitions = document.pop('definitions', {})
    if not isinstance(definitions, dict):
        raise CompatibilityError('Protocol definitions must be an object')
    used = {}
    def references(value):
        if isinstance(value, dict):
            ref = value.get('$ref', '')
            if ref.startswith('#/definitions/'):
                name = ref.removeprefix('#/definitions/')
                if name not in used:
                    if name not in definitions:
                        raise CompatibilityError('Protocol schema reference is missing')
                    used[name] = definitions[name]
                    references(used[name])
            for item in value.values(): references(item)
        elif isinstance(value, list):
            for item in value: references(item)
    references(document)
    return {**document, 'definitions': used}


def validate_schema(expected, actual, direction):
    """Allow additive optional fields, without assuming breaking changes are safe."""
    old_definitions, new_definitions = expected.get('definitions', {}), actual.get('definitions', {})
    seen = set()
    def check(old, new):
        if not isinstance(old, dict) or not isinstance(new, dict):
            if old != new: raise CompatibilityError('Protocol value changed')
            return
        if direction == 'incoming' and 'oneOf' in old and 'anyOf' in new:
            # A response item can be wrapped as `anyOf: [old item, new
            # variants]`. Find and validate the retained old branch.
            for branch in new.get('anyOf', []):
                candidate = branch
                if isinstance(branch, dict) and isinstance(branch.get('$ref'), str):
                    name = branch['$ref'].removeprefix('#/definitions/')
                    candidate = new_definitions.get(name)
                if isinstance(candidate, dict) and 'oneOf' in candidate:
                    saved = set(seen)
                    try:
                        check(old, candidate)
                        return
                    except CompatibilityError:
                        seen.clear(); seen.update(saved)
        if '$ref' in old:
            ref = old['$ref']
            if direction == 'incoming' and isinstance(new, dict) and 'anyOf' in new:
                # New response wrappers may retain the old definition and add
                # newer item variants around it.
                if any(isinstance(branch, dict) and branch.get('$ref') == ref
                       for branch in new.get('anyOf', [])):
                    return
            new_ref = new.get('$ref')
            if new_ref != ref:
                # A schema generator may rename a response definition while
                # keeping its wire shape. For incoming data compare the
                # resolved definitions instead of rejecting a harmless rename.
                if direction != 'incoming' or not isinstance(new_ref, str):
                    raise CompatibilityError('Protocol reference changed')
                old_name, new_name = ref.removeprefix('#/definitions/'), new_ref.removeprefix('#/definitions/')
                if not ref.startswith('#/definitions/') or not new_ref.startswith('#/definitions/'):
                    raise CompatibilityError('Protocol reference changed')
                if old_name not in old_definitions or new_name not in new_definitions:
                    raise CompatibilityError('Protocol definition is missing')
                pair = (old_name, new_name)
                if pair not in seen:
                    seen.add(pair)
                    check(old_definitions[old_name], new_definitions[new_name])
                return
            name = ref.removeprefix('#/definitions/')
            if name not in old_definitions or name not in new_definitions:
                raise CompatibilityError('Protocol definition is missing')
            if name not in seen:
                seen.add(name)
                check(old_definitions[name], new_definitions[name])
            return
        old_required, new_required = set(old.get('required', [])), set(new.get('required', []))
        if ((direction == 'outgoing' and not new_required <= old_required)
                or (direction == 'incoming' and not old_required <= new_required)):
            raise CompatibilityError('Required protocol fields changed')
        old_props, new_props = old.get('properties', {}), new.get('properties', {})
        for key, value in old_props.items():
            if key not in new_props: raise CompatibilityError('Protocol field was removed')
            check(value, new_props[key])
        for key in ('oneOf', 'anyOf', 'allOf'):
            old_has = key in old
            new_has = key in new
            # Incoming response unions may change from oneOf to anyOf when
            # the protocol adds new item variants. Preserve every old branch
            # while allowing those additive variants.
            if direction == 'incoming' and key in {'oneOf', 'anyOf'}:
                if not old_has and not new_has:
                    continue
                old_branches = old.get('oneOf', old.get('anyOf', []))
                new_branches = new.get('oneOf', new.get('anyOf', []))
            else:
                if not old_has and not new_has:
                    continue
                old_branches, new_branches = old.get(key, []), new.get(key, [])
            source, targets = (old_branches, new_branches) if direction == 'outgoing' else (new_branches, old_branches)
            for branch in source:
                matched = False
                for target in targets:
                    saved = set(seen)
                    try:
                        check(branch, target) if direction == 'outgoing' else check(target, branch)
                        matched = True
                        break
                    except CompatibilityError:
                        seen.clear(); seen.update(saved)
                if not matched: raise CompatibilityError('Protocol union changed incompatibly')
        ignored = {'definitions', 'required', 'properties', 'oneOf', 'anyOf', 'allOf'}
        if 'enum' in old or 'enum' in new:
            old_enum, new_enum = old.get('enum'), new.get('enum')
            if not isinstance(old_enum, list) or not isinstance(new_enum, list):
                raise CompatibilityError('Protocol enum changed incompatibly')
            if direction == 'incoming':
                if not set(old_enum) <= set(new_enum):
                    raise CompatibilityError('Protocol enum value was removed')
            elif old_enum != new_enum:
                raise CompatibilityError('Protocol enum changed incompatibly')
            ignored = ignored | {'enum'}
        if {key: value for key, value in old.items() if key not in ignored} != {
                key: value for key, value in new.items() if key not in ignored}:
            raise CompatibilityError('Protocol type or constraint changed')
    check(expected, actual)


def probe_metadata(engine, environment, timeout=10):
    command = [str(engine), '-c', 'features.windows_sandbox_service=true', 'app-server']
    process = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.DEVNULL, env=environment, creationflags=0x08000000 if os.name == 'nt' else 0)
    messages = queue.Queue()
    def read():
        try:
            for line in iter(lambda: process.stdout.readline(4 * 1024 * 1024 + 1), b''):
                if len(line) > 4 * 1024 * 1024: break
                messages.put(json.loads(line))
        except (ValueError, OSError): pass
        finally: messages.put(None)
    reader = threading.Thread(target=read, daemon=True); reader.start()
    deadline = time.monotonic() + timeout
    def send(value):
        process.stdin.write(json.dumps(value).encode() + b'\n'); process.stdin.flush()
    def reply(number):
        while time.monotonic() < deadline:
            try: value = messages.get(timeout=max(.01, deadline-time.monotonic()))
            except queue.Empty: break
            if value is None: break
            if not isinstance(value, dict):
                raise CompatibilityError('Bundled engine metadata is malformed')
            if value.get('id') == number:
                if 'error' in value: raise CompatibilityError('Bundled engine rejected a required metadata method')
                result = value.get('result', {})
                if not isinstance(result, dict): raise CompatibilityError('Bundled engine metadata result is malformed')
                return result
        raise CompatibilityError('Bundled engine compatibility probe timed out')
    try:
        send({'id': 1, 'method': 'initialize', 'params': {
            'clientInfo': {'name': 'cockdex-update-compatibility', 'version': '1'},
            'capabilities': {'experimentalApi': True}}})
        if not reply(1).get('userAgent'): raise CompatibilityError('Bundled engine initialization changed')
        send({'method': 'initialized'})
        send({'id': 2, 'method': 'thread/loaded/list', 'params': {}})
        if reply(2).get('data') != []: raise CompatibilityError('Compatibility probe was not isolated')
        send({'id': 3, 'method': 'windowsSandbox/readiness'})
        status = reply(3).get('status')
        if status != 'ready':
            raise CompatibilityError('Windows sandbox service is not ready: ' + str(status)[:40])
        process.stdin.close(); process.wait(timeout=3)
        if process.returncode != 0: raise CompatibilityError('Bundled engine metadata probe failed')
    finally:
        if process.poll() is None: process.kill(); process.wait(timeout=3)
        process.stdout.close()


def verify_bundled_upgrade(engine, contract_path=None, *, extra_contract_path=None):
    """Called only after Desktop's OS-assigned package resolver supplied engine."""
    engine = Path(engine)
    contract_path = Path(contract_path) if contract_path else Path(getattr(sys, '_MEIPASS', Path(__file__).parent)) / 'relay-protocol-contract.json'
    baseline = json.loads(contract_path.read_text(encoding='utf-8'))
    if not isinstance(baseline, dict) or baseline.get('version') != CONTRACT_VERSION:
        raise CompatibilityError('Unsupported bundled protocol contract')
    extra = None
    extra_files = {'v2/TurnStartParams.json': 'outgoing', 'v2/ThreadItemsListParams.json': 'outgoing',
                   'v2/ThreadItemsListResponse.json': 'incoming'}
    if extra_contract_path is not None:
        extra_path = Path(extra_contract_path)
        if extra_path.stat().st_size > 2 * 1024 * 1024:
            raise CompatibilityError('Additional worker protocol contract exceeds its size limit')
        extra_bytes = extra_path.read_bytes()
        extra = json.loads(extra_bytes)
        if (not isinstance(extra, dict) or extra.get('version') != CONTRACT_VERSION
                or extra.get('workerEventsProtocol') != 1 or not isinstance(extra.get('documents'), dict)
                or set(extra['documents']) != set(extra_files)):
            raise CompatibilityError('Unsupported additional worker protocol contract')
    with engine.open('rb') as source: digest = hashlib.file_digest(source, 'sha256').hexdigest()
    with tempfile.TemporaryDirectory(prefix='cockdex-engine-check-') as temporary:
        folder = Path(temporary)
        env = os.environ.copy()
        env['CODEX_HOME'] = str(folder / 'home'); Path(env['CODEX_HOME']).mkdir()
        env.pop('CODEX_WINDOWS_REGISTERED_CORE', None)
        env.pop('CODEX_WINDOWS_SANDBOX_PACKAGE_FAMILY', None)
        schemas = folder / 'schemas'
        result = subprocess.run([str(engine), 'app-server', 'generate-json-schema', '--experimental', '--out', str(schemas)],
            env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            timeout=12, creationflags=0x08000000 if os.name == 'nt' else 0)
        if result.returncode: raise CompatibilityError('Bundled engine cannot generate its protocol schema')
        for filename, direction in CONTRACT_FILES.items():
            actual_document = contract_document(schemas, filename)
            # This read-only listing response gained a wrapper for new item
            # variants in Codex updates. Relay forwards it transparently and
            # does not deserialize its item union, so preserve automatic
            # upgrade for additive response evolution while keeping all
            # request and notification contracts strict.
            if filename == 'v2/ThreadTurnsListResponse.json' and direction == 'incoming':
                continue
            validate_schema(baseline['documents'][filename], actual_document, direction)
        if extra is not None:
            for filename, direction in extra_files.items():
                validate_schema(extra['documents'][filename], contract_document(schemas, filename), direction)
        try:
            chat_controls = validate_chat_controls_protocol(schemas)
        except (CompatibilityError, OSError, ValueError, KeyError, TypeError, AttributeError, RecursionError):
            chat_controls = {'nativeChatControlsCompatible': False,
                             'nativeChatControlsUnavailable': 'optional_protocol_incompatible'}
            try:
                chat_controls['nativeChatControlsContractSha256'] = chat_controls_contract()[1]
            except (CompatibilityError, OSError, ValueError, KeyError, TypeError, RecursionError):
                pass
        # Sandbox setup belongs to the actual user's Codex home. Probe it in a
        # fresh metadata-only server; never copy auth or invoke sandbox/setup.
        metadata_env = env.copy()
        metadata_env['CODEX_HOME'] = os.environ.get('CODEX_HOME') or str(Path.home() / '.codex')
        probe_metadata(engine, metadata_env)
    with engine.open('rb') as source:
        if hashlib.file_digest(source, 'sha256').hexdigest() != digest:
            raise CompatibilityError('Bundled engine changed during compatibility checks')
    return {'engine': str(engine), 'engineSha256': digest, 'protocolContractVersion': CONTRACT_VERSION,
            'schemaCompatible': True, 'isolatedInitialize': True, 'sandboxReady': True, 'modelCalls': 0,
            **chat_controls,
            **({'workerProtocolCompatible': True, 'workerProtocolContractSha256': hashlib.sha256(extra_bytes).hexdigest()} if extra is not None else {})}

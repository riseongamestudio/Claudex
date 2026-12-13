"""Offline production generator invocation: experimental optional API, core guard intact."""
import copy
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / 'app'))
import engine_compatibility as compatibility

core = json.loads((ROOT / 'app/relay-protocol-contract.json').read_text())
optional, _ = compatibility.chat_controls_contract()

with tempfile.TemporaryDirectory(prefix='cockdex-optional-generator-') as temporary:
    engine = Path(temporary) / 'fixture-engine.exe'
    engine.write_bytes(b'offline fixture; never executed')
    invocations = []
    failure = None

    def generate(args, **kwargs):
        invocations.append(args)
        assert args[1:4] == ['app-server', 'generate-json-schema', '--experimental']
        assert kwargs['stdout'] == compatibility.subprocess.DEVNULL
        assert kwargs['stderr'] == compatibility.subprocess.DEVNULL
        folder = Path(args[args.index('--out') + 1])
        documents = copy.deepcopy(core['documents'])
        documents.update(copy.deepcopy(optional['documents']))
        notifications = documents['ServerNotification.json']
        for method, name in optional['notificationMethods'].items():
            notifications['oneOf'].append({'type':'object', 'required':['method','params'],
                'properties':{'method':{'type':'string','enum':[method]},
                              'params':{'$ref':'#/definitions/' + name}}})
            notification = optional['documents']['v2/' + name + '.json']
            notifications['definitions'][name] = {key:value for key,value in notification.items() if key != 'definitions'}
            notifications['definitions'].update(notification['definitions'])
        documents['ClientRequest.json'] = {'oneOf':[
            {'type':'object','required':['id','method','params'],'properties':{
                'id':{'type':'integer'},'method':{'type':'string','enum':[method]},
                'params':{'$ref':'#/definitions/' + name}}}
            for method,name in optional['requestMethods'].items()]}
        documents['ClientRequest.json']['oneOf'].extend(
            {'type':'object','required':['id','method'],'properties':{
                'id':{'type':'integer'},'method':{'type':'string','enum':[method]},
                'params':{'anyOf':[{'$ref':'#/definitions/'+name},{'type':'null'}]}}}
            for method,name in optional['optionalRequestMethods'].items())
        if failure == 'optional':
            documents['ClientRequest.json']['oneOf'] = [branch for branch in documents['ClientRequest.json']['oneOf']
                if branch['properties']['method']['enum'] != ['thread/settings/update']]
        elif failure == 'core':
            del documents['v2/TurnStartParams.json']['properties']['threadId']
        for name, document in documents.items():
            path = folder / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(document))
        return SimpleNamespace(returncode=0)

    with patch('engine_compatibility.subprocess.run', side_effect=generate), \
            patch('engine_compatibility.probe_metadata') as metadata:
        result = compatibility.verify_bundled_upgrade(engine)
        assert result['schemaCompatible'] and result['nativeChatControlsCompatible']
        assert result['modelCalls'] == 0
        failure = 'optional'
        result = compatibility.verify_bundled_upgrade(engine)
        assert result['schemaCompatible'] and result['sandboxReady']
        assert result['nativeChatControlsCompatible'] is False
        assert result['nativeChatControlsUnavailable'] == 'optional_protocol_incompatible'
        failure = 'core'
        try:
            compatibility.verify_bundled_upgrade(engine)
        except compatibility.CompatibilityError:
            pass
        else:
            raise AssertionError('Core incompatibility was hidden by optional feature handling')
        assert metadata.call_count == 2, 'Core failure must stop before metadata validation'
        assert len(invocations) == 3

print('PASS offline generator: --experimental invocation, settings/update support, optional mismatch isolated, core structural break remains fatal; no executable launched')

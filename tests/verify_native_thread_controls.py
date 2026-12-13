"""Native protocol boundaries; no Desktop, model inference, auth or live mutation."""
from pathlib import Path
import copy
import sys
import uuid
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from native_thread_controls import NativeThreadControls

TARGET, FOREIGN, EPOCH = [str(uuid.uuid4()) for _ in range(3)]
class Error(Exception):
    def __init__(self, message, status=409):
        super().__init__(message)
        self.status = status
class Owner:
    epoch, alive = EPOCH, True
    def __init__(self):
        self.calls, self.fail, self.wrong, self.active = [], False, False, False
        self.mutate_rights, self.missing_rights = False, False
        self.settings_updates, self.rights_changed = 0, False
        self.model, self.effort = 'model-a', 'high'
        self.goal = None
    def call_owner(self, method, params):
        self.calls.append((method, copy.deepcopy(params)))
        if method == 'thread/read':
            return {'thread': {'id': TARGET, 'model': self.model, 'reasoningEffort': self.effort,
                               'modelProvider': 'fixture', 'status': {'type': 'active' if self.active else 'idle'}}}
        if method == 'thread/goal/get':
            return {'goal': copy.deepcopy(self.goal)}
        if method == 'model/list':
            return {'data': [{'id': 'a', 'model': 'model-a', 'displayName': 'A', 'hidden': False,
                              'supportedReasoningEfforts': [{'reasoningEffort': 'high'}, {'reasoningEffort': 'low'}]},
                             {'id': 'hidden', 'model': 'secret', 'hidden': True, 'supportedReasoningEfforts': []}]}
        if self.fail:
            raise Error('Native response uncertain', 504)
        if method == 'thread/compact/start':
            return {}
        if method == 'thread/goal/set':
            self.goal = {'threadId': FOREIGN if self.wrong else TARGET,
                         'objective': params.get('objective', 'unchanged'), 'status': params.get('status', 'active'),
                         'tokenBudget': params.get('tokenBudget')}
            return {'goal': copy.deepcopy(self.goal)}
        if method == 'thread/goal/clear':
            self.goal = None
            return {'cleared': True}
        if method == 'thread/settings/update':
            self.model, self.effort = params['model'], params['effort']
            self.settings_updates += 1
            if self.mutate_rights:
                self.rights_changed = True
            return {}
        if method == 'thread/resume':
            value = {'thread': {'id': TARGET}, 'model': self.model, 'reasoningEffort': self.effort,
                    'modelProvider': 'fixture', 'cwd': 'D:/Fixture', 'approvalPolicy': 'on-request',
                    'approvalsReviewer': 'user', 'sandbox': {'type': 'read-only' if self.rights_changed else 'workspace-write'}}
            if self.missing_rights:
                value.pop('approvalPolicy')
            return value
        raise AssertionError(method)

def command(action, **extra):
    return {'epoch': EPOCH, 'thread_id': TARGET, 'operation_id': str(uuid.uuid4()),
            'user_action': True, 'action': action, **extra}
def rejects(run):
    try:
        run()
    except (Error, ValueError):
        return
    raise AssertionError('Expected rejection')

owner = Owner()
service = NativeThreadControls(owner, Error)
assert service.read({'epoch': EPOCH, 'thread_id': TARGET})['goal'] is None
assert [method for method, _ in owner.calls] == ['thread/read', 'thread/goal/get']
assert service.models({'epoch': EPOCH, 'thread_id': TARGET})['models'][0]['efforts'][0]['value'] == 'high'
assert len(service.models({'epoch': EPOCH, 'thread_id': TARGET})['models']) == 1
for body in [command('compact', epoch=FOREIGN), command('compact', user_action=False),
             command('compact', approvalPolicy='never'), command('goal_set', objective=''),
             command('goal_set', objective='x' * 4001), command('goal_set', token_budget=True),
             command('goal_set', status='usageLimited'), command('goal_set')]:
    before = len(owner.calls)
    rejects(lambda: service.mutate(body))
    assert len(owner.calls) == before, 'Invalid human control reached the native engine'
owner.active = True
rejects(lambda: service.mutate(command('compact')))
assert service.mutate(command('configure', model='model-a', effort='low'))['state'] == 'accepted'
assert not any(method == 'thread/compact/start' for method, _ in owner.calls)
owner.active = False
for model, effort in [('unknown', 'high'), ('secret', 'high'), ('model-a', 'invented')]:
    before = sum(method == 'thread/resume' for method, _ in owner.calls)
    rejects(lambda: service.mutate(command('configure', model=model, effort=effort)))
    assert sum(method == 'thread/resume' for method, _ in owner.calls) == before
result = service.mutate(command('configure', model='model-a', effort='low'))
assert result['state'] == 'accepted' and result['native']['reasoningEffort'] == 'low'
assert [params for method, params in owner.calls if method == 'thread/settings/update'][-1] == {
    'threadId': TARGET, 'model': 'model-a', 'effort': 'low'}
goal = command('goal_set', objective='Finish the real selected chat', status='active', token_budget=50000)
result = service.mutate(goal)
assert result['state'] == 'accepted'
assert owner.calls[-1] == ('thread/goal/set', {'threadId': TARGET, 'objective': goal['objective'],
                                             'status': 'active', 'tokenBudget': 50000, 'origin': 'user'})
before = len(owner.calls)
assert service.mutate(goal) == result and len(owner.calls) == before, 'Duplicate human UUID dispatched twice'
rejects(lambda: service.mutate({**goal, 'objective': 'Conflicting request'}))
assert service.mutate(command('goal_clear'))['state'] == 'accepted'
owner.fail = True
uncertain = command('compact')
result = service.mutate(uncertain)
assert result['state'] == 'uncertain' and not result['retry_safe']
before = len(owner.calls)
assert service.mutate(uncertain) == result and len(owner.calls) == before, 'Uncertain compact was retried'
owner.fail = False
owner.wrong = True
assert service.mutate(command('goal_set', objective='Wrong-target result must fail closed'))['state'] == 'uncertain'
owner.wrong = False
owner.goal = None
owner.missing_rights = True
before = sum(method == 'thread/resume' and 'model' in params for method, params in owner.calls)
malformed_baseline = command('configure', model='model-a', effort='high')
assert service.mutate(malformed_baseline)['state'] == 'uncertain'
assert sum(method == 'thread/resume' and 'model' in params for method, params in owner.calls) == before
before = len(owner.calls)
assert service.mutate(malformed_baseline)['state'] == 'uncertain' and len(owner.calls) == before
owner.missing_rights = False
owner.mutate_rights = True
assert service.mutate(command('configure', model='model-a', effort='high'))['state'] == 'uncertain'
owner.mutate_rights = False

# Permission-profile provenance is independent of the legacy sandbox summary.
# Exact presence and null/value equality are all part of preservation.
class ProfileOwner(Owner):
    def __init__(self, before, after):
        super().__init__();self.before, self.after = before, after
    def call_owner(self, method, params):
        value = super().call_owner(method, params)
        if method == 'thread/resume':
            profile = self.after if self.settings_updates else self.before
            if profile != 'absent':
                value['activePermissionProfile'] = copy.deepcopy(profile)
        return value

for old, new, outcome in [
        ('absent','absent','accepted'),(None,None,'accepted'),
        ({'id':'original','source':'fixture'},{'id':'original','source':'fixture'},'accepted'),
        ('absent',None,'uncertain'),(None,'absent','uncertain'),
        ({'id':'original'},{'id':'different'},'uncertain'),
        ({'id':'original'},None,'uncertain'),(None,{'id':'added'},'uncertain')]:
    candidate_owner = ProfileOwner(old,new);candidate = NativeThreadControls(candidate_owner,Error)
    body = command('configure',model='model-a',effort='low')
    assert candidate.mutate(body)['state'] == outcome
    count = len(candidate_owner.calls)
    assert candidate.mutate(body)['state'] == outcome and len(candidate_owner.calls) == count

class BaselineFailureOwner(Owner):
    def __init__(self, kind):
        super().__init__();self.kind = kind
    def call_owner(self, method, params):
        if method == 'thread/resume' and 'model' not in params:
            self.calls.append((method,copy.deepcopy(params)))
            if self.kind == 'malformed':
                return {'thread':'wrong shape'}
            if self.kind == 'local':
                raise OSError('Local response failed')
            failure = Error('Native baseline rejected' if self.kind == 'rejected' else 'Native baseline uncertain',
                            409 if self.kind == 'rejected' else 504)
            if self.kind == 'rejected':
                failure.native_rejected = True
            raise failure
        return super().call_owner(method,params)

for kind in ['timeout','rejected','malformed','local']:
    candidate_owner = BaselineFailureOwner(kind);candidate = NativeThreadControls(candidate_owner,Error)
    body = command('configure',model='model-a',effort='low')
    result = candidate.mutate(body)
    assert result['state'] == ('rejected' if kind == 'rejected' else 'uncertain')
    assert result['retry_safe'] == (kind == 'rejected')
    count = len(candidate_owner.calls)
    assert candidate.mutate(body) == result and len(candidate_owner.calls) == count
    assert sum(method=='thread/resume' for method,_ in candidate_owner.calls) == 1
    assert len(candidate.operations) == 1
service.observe('thread/tokenUsage/updated', {'threadId': TARGET, 'turnId': 'fixture-turn',
                'tokenUsage': {'last': {'inputTokens': 400}, 'total': {'totalTokens': 9000000}, 'modelContextWindow': 32000}})
usage = service.read({'epoch': EPOCH, 'thread_id': TARGET})['observed']['token_usage']
assert usage['last']['inputTokens'] == 400 and usage['total']['totalTokens'] == 9000000
assert usage['model_context_window'] == 32000
assert service.read({'epoch': EPOCH, 'thread_id': TARGET})['context_is_lifetime_total'] is False
while len(service.operations) < 512:
    service.operations[str(uuid.uuid4())] = {'fingerprint': 'retained', 'result': {'state': 'uncertain'}}
before = len(owner.calls)
rejects(lambda: service.mutate(command('compact')))
assert len(owner.calls) == before and service.mutate(uncertain)['state'] == 'uncertain'
print('PASS native chat-control candidate: exact owner/human/target binding, model/effort catalog, rights-preserving params, active rejection, goal user provenance, duplicate/uncertain no replay, separate token last/lifetime fields; offline only')

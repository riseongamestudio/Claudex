"""Opt-in, fixed public native maintenance sequence. No generic RPC endpoint.

Only a hash-reviewed local plan can enable this adapter. All content and paths
come from that plan, never HTTP input. Unknown outcomes are inspect-only.
"""
from __future__ import annotations
import hashlib
import json
from pathlib import Path
import sqlite3
import threading
import time
import uuid

SETTINGS = ('model', 'modelProvider', 'cwd', 'approvalPolicy', 'approvalsReviewer', 'sandbox', 'reasoningEffort')
FINAL = {'completed', 'blocked', 'uncertain'}


class RecoveryFailure(Exception):
    pass


def _uuid(value):
    return isinstance(value, str) and str(uuid.UUID(value)) == value


def _digest(value):
    return hashlib.sha256(value).hexdigest()


class NativeContextRecovery:
    UNLOAD_SECONDS = 90
    COMPACT_SECONDS = 45
    POLL_SECONDS = .5

    def __init__(self, owner, error_type, plan_path=None, plan_sha256=None):
        self.owner, self.error_type = owner, error_type
        self.enabled = False
        self.condition = threading.Condition(threading.RLock())
        self.operation_lock = threading.Lock()
        self.worker = None
        if plan_path is None and plan_sha256 is None:
            return
        self.plan_path = Path(plan_path)
        if (not self.plan_path.is_absolute() or self.plan_path.is_symlink()
                or not self.plan_path.is_file() or self.plan_path.stat().st_size > 2 * 1024 * 1024):
            raise ValueError('Invalid local recovery plan')
        raw = self.plan_path.read_bytes()
        if _digest(raw) != plan_sha256:
            raise ValueError('Recovery plan hash mismatch')
        def unique(pairs):
            result = {}
            for key, value in pairs:
                if key in result:
                    raise ValueError('Duplicate recovery plan key')
                result[key] = value
            return result
        self.plan = json.loads(raw, object_pairs_hook=unique,
            parse_constant=lambda _: (_ for _ in ()).throw(ValueError('Invalid plan number')))
        p = self.plan
        if (set(p) != {'schema_version','operation_id','target_thread_id','expected_last_turn_id',
                       'original_rollout','expected_settings','original_token_budget','items'}
                or type(p['schema_version']) is not int or p['schema_version'] != 1
                or not all(_uuid(p[k]) for k in ('operation_id','target_thread_id','expected_last_turn_id'))
                or p['original_token_budget'] is not False
                or not (p['expected_settings']=='preserve_observed' or
                        isinstance(p['expected_settings'],dict) and set(p['expected_settings'])==set(SETTINGS))
                or not isinstance(p['items'], list) or not 1 <= len(p['items']) <= 16):
            raise ValueError('Invalid recovery plan schema')
        for item in p['items']:
            if (not isinstance(item, dict) or set(item) != {'text','sha256'}
                    or not isinstance(item['text'], str) or not item['text'].strip()
                    or '\0' in item['text'] or len(item['text'].encode('utf-8')) > 256 * 1024
                    or _digest(item['text'].encode('utf-8')) != item['sha256']):
                raise ValueError('Invalid retained recovery text')
        if len({item['sha256'] for item in p['items']}) != len(p['items']):
            raise ValueError('Recovery text hashes must be distinct')
        original = p['original_rollout']
        if (not isinstance(original, dict) or set(original) != {'path','sha256','bytes'}
                or not Path(original['path']).is_absolute() or Path(original['path']).is_symlink()
                or type(original['bytes']) is not int or original['bytes'] <= 0):
            raise ValueError('Invalid original rollout evidence')
        self.plan_sha256 = plan_sha256
        self.database = str(self.plan_path) + '.operations.sqlite'
        with self._db() as db:
            db.execute('CREATE TABLE IF NOT EXISTS recovery_v1(id TEXT PRIMARY KEY, plan_hash TEXT NOT NULL, state TEXT NOT NULL)')
            row = db.execute('SELECT plan_hash,state FROM recovery_v1 WHERE id=?', (p['operation_id'],)).fetchone()
            if row and row[0] != plan_sha256:
                raise ValueError('Recovery operation plan conflict')
            state = json.loads(row[1]) if row else {'phase':'planned','operation_id':p['operation_id'],
                'plan_sha256':plan_sha256,'target_thread_id':p['target_thread_id'], 'native_write_started':False}
            if state['phase'] not in FINAL | {'planned'}:
                state.update(phase='uncertain', reason='owner_restart_during_recovery')
            db.execute('INSERT OR REPLACE INTO recovery_v1 VALUES(?,?,?)',
                       (p['operation_id'],plan_sha256,json.dumps(state)))
        self.state = state
        self.enabled = True

    def _db(self):
        class Database:
            def __init__(inner, path): inner.path = path
            def __enter__(inner):
                inner.db = sqlite3.connect(inner.path, timeout=5)
                inner.db.execute('PRAGMA journal_mode=WAL'); inner.db.execute('PRAGMA synchronous=FULL')
                return inner.db
            def __exit__(inner, typ, value, trace):
                try: inner.db.rollback() if typ else inner.db.commit()
                finally: inner.db.close()
        return Database(self.database)

    def _save(self, **values):
        with self.condition:
            updated = dict(self.state, **values)
            with self._db() as db:
                db.execute('UPDATE recovery_v1 SET state=? WHERE id=?',
                           (json.dumps(updated), self.plan['operation_id']))
            self.state = updated
            self.condition.notify_all()

    def target_is_blocked(self, thread_id):
        if not self.enabled or thread_id != self.plan['target_thread_id']:
            return False
        with self.condition:
            return self.state['phase'] not in {'planned','completed','blocked'}

    def _error(self, code):
        raise self.error_type(code, 409)

    def handle(self, body):
        if not self.enabled:
            self._error('native_context_recovery_disabled')
        if (not isinstance(body, dict) or set(body) != {'epoch','operation_id','plan_sha256','action'}
                or body.get('operation_id') != self.plan['operation_id']
                or body.get('plan_sha256') != self.plan_sha256
                or body.get('epoch') != self.owner.epoch or not self.owner.alive
                or body.get('action') not in {'preflight','start','status'}):
            self._error('native_context_recovery_binding_mismatch')
        if body['action'] == 'preflight':
            if not self.operation_lock.acquire(blocking=False):
                return self.status()
            try:
                if self.state['phase'] != 'planned': return self.status()
                with self.owner.maintenance_lock(self.plan['target_thread_id']):
                    self._preflight(body['epoch'])
            except Exception:
                self._save(phase='uncertain' if self.state.get('native_write_started') else 'blocked',
                           reason='native_context_recovery_preflight_failed')
                self._error('native_context_recovery_preflight_failed')
            finally:
                self.operation_lock.release()
            return dict(self.status(), preflight_ready=True)
        if body['action'] == 'start':
            if not self.operation_lock.acquire(blocking=False): return self.status()
            if self.state['phase'] != 'planned':
                self.operation_lock.release()
                return self.status()
            try:
                with self._db() as db:
                    db.execute('BEGIN IMMEDIATE')
                    row=db.execute('SELECT state FROM recovery_v1 WHERE id=?',
                                   (self.plan['operation_id'],)).fetchone()
                    durable=json.loads(row[0])
                    if durable['phase']!='planned':
                        self.state=durable
                        self.operation_lock.release()
                        return self.status()
                    updated=dict(durable,phase='preparing',epoch=body['epoch'])
                    db.execute('UPDATE recovery_v1 SET state=? WHERE id=?',
                               (json.dumps(updated),self.plan['operation_id']))
                    self.state=updated
                self.worker = threading.Thread(target=self._run, args=(body['epoch'],),
                                               daemon=True, name='native-context-recovery')
                self.worker.start()
            except Exception:
                if self.worker is None or self.worker.ident is None:
                    try: self._save(phase='blocked',reason='maintenance_worker_not_started')
                    finally: self.operation_lock.release()
                self._error('native_context_recovery_start_failed')
        return self.status()

    def status(self):
        if not self.enabled: return {'enabled':False,'phase':'disabled'}
        with self.condition:
            return {key:value for key,value in self.state.items() if key not in {'effective_settings','terminal_turns'}}

    def _call(self, method, params, epoch):
        if self.owner.epoch != epoch or not self.owner.alive:
            raise RecoveryFailure('owner_changed')
        transport_valid=getattr(self.owner,'maintenance_transport_valid',None)
        if callable(transport_valid) and transport_valid() is not True:
            raise RecoveryFailure('native_transport_interference')
        return self.owner.call_owner(method, params, timeout=8)

    def _idle(self, epoch, expected_turn, allow_unloaded=False):
        p = self.plan
        thread = self._call('thread/read', {'threadId':p['target_thread_id'],'includeTurns':False}, epoch).get('thread', {})
        if (thread.get('id') != p['target_thread_id'] or thread.get('parentThreadId')
                or thread.get('forkedFromId') or thread.get('status',{}).get('type') not in
                    ({'idle','systemError','notLoaded'} if allow_unloaded else {'idle','systemError'})
                or not str(thread.get('originator','')).casefold().startswith('codex desktop')
                or isinstance(thread.get('source'), dict)):
            raise RecoveryFailure('target_not_original_idle_desktop_root')
        page = self._call('thread/turns/list', {'threadId':p['target_thread_id'],'limit':1,'sortDirection':'desc'}, epoch)
        entries = page.get('data', [])
        turn = entries[0].get('turn', entries[0]) if entries else {}
        if turn.get('id') != expected_turn or turn.get('status') not in {'completed','failed','interrupted'}:
            raise RecoveryFailure('target_turn_changed_or_busy')
        snapshot = self.owner.snapshot()
        if (not isinstance(snapshot.get('pending'), list)
                or any(row.get('thread_id') == p['target_thread_id'] for row in snapshot['pending'])):
            raise RecoveryFailure('pending_approval_or_snapshot_unavailable')
        goal=self._call('thread/goal/get',{'threadId':p['target_thread_id']},epoch)
        if not isinstance(goal,dict) or 'goal' not in goal or goal['goal'] is not None:
            raise RecoveryFailure('native_goal_present_or_unverified')

    def _settings(self, result):
        if result.get('thread',{}).get('id') != self.plan['target_thread_id']:
            raise RecoveryFailure('resume_target_mismatch')
        if not all(key in result for key in SETTINGS):
            raise RecoveryFailure('effective_settings_unavailable')
        observed={key:result[key] for key in SETTINGS}
        expected=self.plan['expected_settings']
        if expected=='preserve_observed':
            expected=self.state.get('effective_settings')
            if expected is None:
                self._save(effective_settings=observed,
                    effective_settings_sha256=_digest(json.dumps(observed,sort_keys=True,separators=(',',':')).encode()))
                return
        if observed != expected:
            raise RecoveryFailure('effective_settings_changed')

    def _prefix(self, exact=False):
        evidence = self.plan['original_rollout']; path = Path(evidence['path'])
        if path.is_symlink(): raise RecoveryFailure('rollout_path_changed')
        with path.open('rb') as stream:
            raw = stream.read(evidence['bytes'])
            if exact and stream.read(1): raise RecoveryFailure('rollout_changed')
        if len(raw) != evidence['bytes'] or _digest(raw) != evidence['sha256']:
            raise RecoveryFailure('original_history_prefix_changed')

    def _preflight(self, epoch):
        if _digest(self.plan_path.read_bytes()) != self.plan_sha256:
            raise RecoveryFailure('reviewed_plan_changed')
        self._prefix()
        self._idle(epoch, self.plan['expected_last_turn_id'],
                   allow_unloaded=not self.state.get('preflight_snapshot_verified',False))
        prior_phase=self.state['phase']; prior_write=self.state.get('native_write_started',False)
        self._save(phase='preflight_resume_pending',native_write_started=True)
        self._settings(self._call('thread/resume', {'threadId':self.plan['target_thread_id'],'excludeTurns':True}, epoch))
        self._save(phase=prior_phase,native_write_started=prior_write)
        self._idle(epoch, self.plan['expected_last_turn_id'])
        self._save(preflight_snapshot_verified=True)

    def _retained_readback(self):
        evidence=self.plan['original_rollout']; latest=None; total=0
        with Path(evidence['path']).open('rb') as stream:
            stream.seek(evidence['bytes'])
            while True:
                line=stream.readline(8*1024*1024+1)
                if not line: break
                total+=len(line)
                if len(line)>8*1024*1024 or total>128*1024*1024:
                    raise RecoveryFailure('retained_readback_bound_exceeded')
                try: row=json.loads(line)
                except (ValueError,UnicodeError): raise RecoveryFailure('retained_readback_incomplete')
                payload=row.get('payload',{}) if isinstance(row,dict) else {}
                if isinstance(payload,dict) and isinstance(payload.get('replacement_history'),list):
                    latest=payload['replacement_history']
        if latest is None: raise RecoveryFailure('compacted_replacement_not_observed')
        expected={item['sha256'] for item in self.plan['items']}; found=[]
        for item in latest:
            if not isinstance(item,dict) or item.get('type')!='message': continue
            content=item.get('content',[])
            if not isinstance(content,list): continue
            for part in content:
                if isinstance(part,dict) and isinstance(part.get('text'),str):
                    digest=_digest(part['text'].encode('utf-8'))
                    if digest in expected:
                        found.append((digest,item.get('role'),part.get('type')))
        if (len(found)!=len(expected) or {item[0] for item in found}!=expected
                or any(role!='assistant' or kind!='output_text' for _,role,kind in found)):
            raise RecoveryFailure('retained_checkpoint_readback_mismatch')
        self._save(retained_text_count=len(found),retained_texts_verified=True)

    def _cycle(self, enabled, epoch, phase):
        p = self.plan
        self._save(phase=phase+'_unsubscribe_pending', native_write_started=True)
        self._call('thread/unsubscribe', {'threadId':p['target_thread_id']}, epoch)
        until = time.monotonic() + self.UNLOAD_SECONDS
        while time.monotonic() < until:
            thread = self._call('thread/read', {'threadId':p['target_thread_id'],'includeTurns':False}, epoch).get('thread',{})
            if thread.get('id') == p['target_thread_id'] and thread.get('status',{}).get('type') == 'notLoaded':
                break
            time.sleep(self.POLL_SECONDS)
        else: raise RecoveryFailure('target_did_not_unload')
        self._save(phase=phase+'_resume_pending')
        result = self._call('thread/resume', {'threadId':p['target_thread_id'],'excludeTurns':True,
                           'config':{'features.token_budget':enabled}}, epoch)
        self._settings(result)
        self._prefix()

    def observe_notifications(self, message):
        # Called by the relay output pump: no owner RPC, waits, or maintenance locks.
        if not self.enabled or not isinstance(message,dict): return
        params = message.get('params',{})
        if not isinstance(params,dict): return
        if params.get('threadId') != self.plan['target_thread_id']: return
        with self.condition:
            if self.state['phase'] != 'compacting': return
            item=params.get('item',{}); turn=params.get('turn',{})
            if message.get('method') == 'item/completed' and isinstance(item,dict) and item.get('type') == 'contextCompaction':
                self.state=dict(self.state,compaction_turn_id=params.get('turnId'),compaction_seen=True)
            elif message.get('method') == 'turn/completed' and isinstance(turn,dict):
                terminals=dict(self.state.get('terminal_turns',{}))
                if len(terminals)<4 and isinstance(turn.get('id'),str):
                    terminals[turn['id']]=turn.get('status')
                    self.state=dict(self.state,terminal_turns=terminals)
            self.condition.notify_all()

    def _run(self, epoch):
        try:
            with self.owner.maintenance_lock(self.plan['target_thread_id']):
                self._preflight(epoch)
                self._cycle(True,epoch,'enable')
                self._idle(epoch,self.plan['expected_last_turn_id'])
                items=[{'item':{'type':'message','role':'assistant','content':[{'type':'output_text','text':
                    item['text']}]},
                    'retention':'alwaysInThread'} for item in self.plan['items']]
                self._save(phase='inject_pending')
                self._call('thread/inject_items',{'threadId':self.plan['target_thread_id'],'items':items},epoch)
                self._idle(epoch,self.plan['expected_last_turn_id'])
                self._save(phase='compacting')
                self._call('thread/compact/start',{'threadId':self.plan['target_thread_id']},epoch)
                until=time.monotonic()+self.COMPACT_SECONDS
                with self.condition:
                    while time.monotonic()<until:
                        turn=self.state.get('compaction_turn_id')
                        if turn and self.state.get('terminal_turns',{}).get(turn)=='completed': break
                        self.condition.wait(min(.5,max(0,until-time.monotonic())))
                    else: raise RecoveryFailure('compact_completion_unproven')
                self._save(compaction_verified_turn=turn)
                self._idle(epoch,turn)
                self._retained_readback()
                self._cycle(False,epoch,'restore')
                self._idle(epoch,turn)
                self._retained_readback()
                self._save(phase='completed', token_budget_restore_requested=False,
                           original_history_prefix_preserved=True)
        except Exception as error:
            reason=str(error) if isinstance(error,RecoveryFailure) else 'native_recovery_operation_failed'
            self._save(phase='uncertain' if self.state.get('native_write_started') else 'blocked',reason=reason)
        finally:
            self.operation_lock.release()

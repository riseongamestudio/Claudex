"""Persistent, headless Codex daemon client. Never starts/restarts the daemon."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import subprocess
import sys
import threading
import uuid
from multiprocessing.connection import Client, Listener

# Client plugin caches must remain byte-identical to the installed package.
sys.dont_write_bytecode = True
from transport import DaemonProxy

MAX_IPC = 1024 * 1024


def send_json(pipe, value):
    payload = json.dumps(value, ensure_ascii=False, allow_nan=False).encode('utf-8')
    if len(payload) > MAX_IPC:
        raise ValueError('IPC message exceeds 1 MiB')
    pipe.send_bytes(payload)


def receive_json(pipe):
    value = json.loads(pipe.recv_bytes(MAX_IPC).decode('utf-8'))
    if not isinstance(value, dict):
        raise ValueError('IPC object required')
    return value


def atomic(path, value):
    temporary = path.with_name(path.name + '.' + uuid.uuid4().hex + '.tmp')
    temporary.write_text(json.dumps(value, ensure_ascii=False, indent=2), encoding='utf-8')
    temporary.replace(path)


class Host:
    def __init__(self, state, name, model, effort, cwd, factory, thread_id=None, claim_unowned=False):
        self.path = Path(state)
        self.path.mkdir(parents=True, exist_ok=True)
        if os.name != 'nt':
            self.path.chmod(0o700)
        self.guard = threading.RLock()
        self.connection = None
        self.closed = False
        self.pending = {}
        self.lock_file = (self.path / 'host.lock').open('a+b')
        if os.name == 'nt':
            import msvcrt
            self.lock_file.seek(0)
            self.lock_file.write(b'0')
            self.lock_file.flush()
            self.lock_file.seek(0)
            msvcrt.locking(self.lock_file.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(self.lock_file.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        self.operations_file = self.path / 'operations.json'
        self.operations = json.loads(self.operations_file.read_text('utf-8')) if self.operations_file.exists() else {}
        self.name, self.model, self.effort = name, model, effort
        saved = self.path / 'status.json'
        if saved.exists():
            saved_id = json.loads(saved.read_text('utf-8')).get('thread_id')
            if saved_id and thread_id and saved_id != thread_id:
                raise RuntimeError('State belongs to a different thread')
            thread_id = thread_id or saved_id
        self.thread_id, self.turn_id, self.status = thread_id, None, 'starting'
        self.log = (self.path / 'events.jsonl').open('a', encoding='utf-8', buffering=1)
        self.lifecycle = self.path / 'lifecycle.json'
        try:
            if not thread_id and self.lifecycle.exists():
                raise RuntimeError('Previous thread creation is uncertain; inspect daemon before retry')
            self.connection = factory(self.event)
            self.connection.rpc('initialize', {'clientInfo': {'name': 'claudex-worker-host', 'version': '1'},
                                               'capabilities': {'experimentalApi': True}})
            self.connection.send({'method': 'initialized', 'params': {}})
            if thread_id:
                uuid.UUID(thread_id)
                if not claim_unowned:
                    raise RuntimeError('Resume requires explicit --claim-unowned after owner handoff')
                try:
                    found = self.connection.rpc('thread/read', {'threadId': thread_id, 'includeTurns': False})['thread']
                except Exception as error:
                    if getattr(error, 'rpc_code', None) == -32600 and str(error) == 'thread not loaded: ' + thread_id:
                        found = {'id': thread_id, 'status': {'type': 'notLoaded'}}
                    else:
                        raise
                if found.get('id') != thread_id or found.get('status', {}).get('type') != 'notLoaded':
                    raise RuntimeError('Refusing resume: target is loaded, unavailable, or has another owner')
                resumed = self.connection.rpc('thread/resume', {'threadId': thread_id, 'excludeTurns': True})['thread']
                if resumed.get('id') != thread_id:
                    raise RuntimeError('Resume returned a different thread')
            else:
                atomic(self.lifecycle, {'status': 'unknown'})
                self.thread_id = self.connection.rpc('thread/start', {'cwd': str(cwd), 'model': model})['thread']['id']
                atomic(self.lifecycle, {'status': 'created', 'thread_id': self.thread_id})
            self.save()
            self.connection.rpc('thread/name/set', {'threadId': self.thread_id, 'name': name})
            self.status = 'idle'
            self.save()
        except BaseException:
            self.close()
            raise

    def save(self):
        with self.guard:
            atomic(self.path / 'status.json', self.snapshot())

    def snapshot(self):
        return {'name': self.name, 'thread_id': self.thread_id, 'turn_id': self.turn_id,
                'status': self.status, 'model': self.model, 'effort': self.effort, 'pid': os.getpid(),
                'pending_requests': list(self.pending.values())}

    def event(self, connection, event):
        # Never reject another client's approval. Expose own requests for the caller to handle.
        with self.guard:
            params = event.get('params', {})
            if event.get('method') == '_disconnected':
                self.status = 'disconnected'
            elif params.get('threadId') != self.thread_id:
                return
            elif 'id' in event:
                key = str(event['id'])
                self.pending[key] = {'id': event['id'], 'method': event['method']}
            elif event.get('method') == 'turn/started':
                self.turn_id = params['turn']['id']
                self.status = 'active'
            elif event.get('method') == 'turn/completed':
                self.status = 'idle'
                self.turn_id = None
            # Never retain message, prompt, tool output, arguments, or approval contents.
            self.log.write(json.dumps({'method': event.get('method'), 'status': self.status}) + '\n')
            self.save()

    def send(self, operation_id, text):
        uuid.UUID(operation_id)
        if not isinstance(text, str) or not text.strip():
            raise ValueError('Nonempty text required')
        digest = hashlib.sha256(text.encode()).hexdigest()
        with self.guard:
            prior = self.operations.get(operation_id)
            if prior:
                if prior['digest'] != digest:
                    raise ValueError('Operation ID reused with different input')
                return prior  # pending/unknown is never resent, including after host restart
            record = {'digest': digest, 'status': 'unknown', 'thread_id': self.thread_id}
            self.operations[operation_id] = record
            atomic(self.operations_file, self.operations)
        params = {'threadId': self.thread_id, 'input': [{'type': 'text', 'text': text}],
                  'model': self.model, 'effort': self.effort, 'clientUserMessageId': operation_id}
        try:
            try:
                result = self.connection.rpc('turn/start', params)
            except Exception as error:
                refused = str(error) in {
                    'failed to submit turn input: ActiveTurnNotSteerable { turn_kind: Review }',
                    'failed to submit turn input: ActiveTurnNotSteerable { turn_kind: Compact }'}
                if not (refused and getattr(error, 'rpc_code', None) == -32603
                        and getattr(error, 'rpc_data', None) is None):
                    raise
                queued = self.connection.rpc('thread/queue/add', params)['queuedSubmission']
                if (not queued.get('id') or queued.get('clientUserMessageId') != operation_id
                        or queued.get('input') != params['input']):
                    raise ValueError('Queue receipt mismatch')
                record.update(status='accepted', queue_id=queued['id'])
            else:
                turn = result['turn']['id']
                if not isinstance(turn, str) or not turn:
                    raise ValueError('Missing turn receipt')
                record.update(status='accepted', turn_id=turn)
        except Exception as error:
            # Even a timeout may have delivered. No fallback route or automatic second mutation.
            record.update(error=type(error).__name__, rpc_code=getattr(error, 'rpc_code', None))
        with self.guard:
            atomic(self.operations_file, self.operations)
        return record

    def close(self):
        if self.closed:
            return
        self.closed = True
        if self.connection:
            self.connection.close()  # only proxy; never kill the daemon or its descendants
        self.log.close()
        self.lock_file.close()


def address(state):
    if os.name != 'nt':
        # macOS sun_path is only 104 bytes. The normal private registration
        # directory includes a full origin hash and can exceed that limit.
        private = Path('/tmp') / ('claudex-ipc-' + str(os.getuid()))
        private.mkdir(mode=0o700, exist_ok=True)
        info = private.lstat()
        if private.is_symlink() or not private.is_dir() or info.st_uid != os.getuid() or info.st_mode & 0o077:
            raise PermissionError('Untrusted worker socket directory')
        key = hashlib.sha256(os.fsencode(Path(state).resolve())).hexdigest()[:40]
        return str(private / (key + '.sock'))
    key = hashlib.sha256(str(Path(state).resolve()).casefold().encode()).hexdigest()[:24]
    return r'\\.\pipe\claudex-worker-' + key


def request(state, body):
    token = bytes.fromhex((Path(state) / 'ipc.key').read_text().strip())
    with Client(address(state), family='AF_PIPE' if os.name == 'nt' else 'AF_UNIX', authkey=token) as pipe:
        send_json(pipe, body)
        if not pipe.poll(30):
            raise TimeoutError('Host receipt missing; inspect same operation ID, do not resend with a new ID')
        return receive_json(pipe)


def main():
    if sys.stdout is not None and hasattr(sys.stdout, 'reconfigure'):
        sys.stdout.reconfigure(encoding='utf-8')
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('command', choices=['run', 'launch', 'send', 'status', 'stop'])
    parser.add_argument('--state', required=True)
    parser.add_argument('--codex')
    parser.add_argument('--cwd', default=os.getcwd())
    parser.add_argument('--name')
    parser.add_argument('--model', default='gpt-6.1-sol')
    parser.add_argument('--effort', default='high')
    parser.add_argument('--thread-id')
    parser.add_argument('--claim-unowned', action='store_true')
    parser.add_argument('--operation-id')
    parser.add_argument('--text-file')
    args = parser.parse_args()
    state = Path(args.state).resolve()
    if args.command == 'launch':
        if not args.name or not args.codex:
            parser.error('launch requires --name and --codex')
        original = sys.argv[1:]
        original[0] = 'run'
        options = {'creationflags': 0x00000008 | 0x00000200 | 0x01000000} if os.name == 'nt' else {'start_new_session': True}
        child = subprocess.Popen([sys.executable, str(Path(__file__).resolve()), *original], stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, **options)
        print(json.dumps({'pid': child.pid, 'status': 'spawned-not-ready'}))
        return
    if args.command in ('send', 'status', 'stop'):
        body = {'command': args.command}
        if args.command == 'send':
            if not args.operation_id or not args.text_file:
                parser.error('send requires --operation-id and --text-file')
            body.update(operation_id=args.operation_id, text=Path(args.text_file).read_text('utf-8'))
        print(json.dumps(request(state, body), ensure_ascii=False))
        return
    if not args.name or not args.codex:
        parser.error('run/launch requires --name and absolute --codex path')
    state.mkdir(parents=True, exist_ok=True)
    try:
        host = Host(state, args.name, args.model, args.effort, args.cwd,
                    lambda callback: DaemonProxy(args.codex, callback, args.cwd), args.thread_id, args.claim_unowned)
        (state / 'startup-error.json').unlink(missing_ok=True)
        token_file = state / 'ipc.key'
        if not token_file.exists():
            token_file.write_text(secrets.token_hex(32))
        if os.name != 'nt':
            token_file.chmod(0o600)
            socket_path = Path(address(state))
            if socket_path.exists():
                socket_path.unlink()  # state lock already acquired; only this host's private endpoint
        with Listener(address(state), family='AF_PIPE' if os.name == 'nt' else 'AF_UNIX', authkey=bytes.fromhex(token_file.read_text().strip())) as listener:
            if os.name != 'nt':
                Path(address(state)).chmod(0o600)
            try:
                while True:
                    try:
                        with listener.accept() as pipe:
                            if not pipe.poll(5):
                                continue
                            body = receive_json(pipe)
                            command = body.get('command')
                            if command == 'send':
                                response = host.send(body['operation_id'], body['text'])
                            else:
                                response = host.snapshot()
                            send_json(pipe, response)
                            if command == 'stop':
                                break
                    except (EOFError, OSError, ValueError) as error:
                        (state / 'ipc-error.txt').write_text(type(error).__name__, encoding='utf-8')
            finally:
                host.close()
    except BaseException as error:
        atomic(state / 'startup-error.json', {'type': type(error).__name__, 'rpc_code': getattr(error, 'rpc_code', None)})
        raise


if __name__ == '__main__':
    main()

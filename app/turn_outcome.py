"""Normalize native terminal records without mistaking a terminal event for success."""


def terminal_outcome(payload, event='task_complete'):
    status = str(payload.get('status') or '').casefold()
    error = payload.get('error')
    if error is not None and error is not False:
        error = error if isinstance(error, dict) else {'message': str(error)}
        message = error.get('message')
        code = error.get('codex_error_info') or error.get('code')
        if isinstance(code, dict):
            code = next(iter(code), 'native_error')
        detail = {'message': str(message or 'Native turn failed.')[:4000],
                  'code': str(code or 'native_error')[:160]}
        return 'failed', detail
    if status in {'failed', 'error', 'systemerror'} or event in {'task_failed', 'turn_failed'}:
        return 'failed', {'message': 'Native turn failed.', 'code': 'native_error'}
    if status == 'blocked':
        return 'blocked', {'message': 'Native turn is blocked.', 'code': 'blocked'}
    if (status in {'cancelled', 'canceled', 'interrupted', 'aborted'}
            or event in {'turn_aborted', 'task_aborted'}):
        return 'cancelled', None
    if event == 'shutdown_complete':
        return 'stopped', None
    if status and status not in {'completed', 'done', 'success'}:
        return 'blocked', {'message': 'Native turn ended with status: ' + status[:160],
                           'code': 'unknown_terminal_status'}
    return 'completed', None

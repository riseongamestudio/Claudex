"""Recent successful output rates, never a historical rate posed as live health."""
import math
import statistics

RECENT_SECONDS = 300
MIN_OUTPUT_TOKENS = 200
MIN_SAMPLES = 3


def number(value):
    return value if type(value) in (int, float) and math.isfinite(value) else 0


def successful(row):
    return row['success'] in (True, 1, 'true') and 200 <= number(row['http_status']) < 300 and not row['error_category']


def summarize_speeds(rows, now):
    """Rows have only allowlisted request columns, newest first including failures."""
    buckets = {}
    for row in rows:
        key = row['account_key']
        bucket = buckets.setdefault(key, {'samples': [], 'requests': 0, 'fast': 0,
                                           'last_success': None, 'latest_error': None})
        bucket['requests'] += 1
        bucket['fast'] += str(row['tier'] or '').lower() in {'fast', 'priority'}
        if bucket['latest_error'] is None:
            bucket['latest_error'] = not successful(row)
        stamp = number(row['timestamp'])
        if successful(row) and now - RECENT_SECONDS <= stamp <= now:
            bucket['last_success'] = max(bucket['last_success'] or 0, stamp)
            duration, tokens = number(row['duration_ms']), number(row['output_tokens'])
            if tokens >= MIN_OUTPUT_TOKENS and duration > 0:
                bucket['samples'].append((stamp, tokens * 1000 / duration))
    result = {}
    for key, bucket in buckets.items():
        count = len(bucket['samples'])
        state = ('recent_error' if bucket['latest_error'] else
                 'no_recent_success' if bucket['last_success'] is None else
                 'insufficient_samples' if count < MIN_SAMPLES else 'ready')
        result[key] = {'speed_n': count,
                       'speed_tps': statistics.median(value for _, value in bucket['samples']) if state == 'ready' else None,
                       '_speed_samples': tuple(bucket['samples']),
                       'speed_state': state, 'speed_last_success_at': bucket['last_success'],
                       'speed_requests': bucket['requests'], 'speed_window_seconds': RECENT_SECONDS,
                       'fast_share': 100 * bucket['fast'] / bucket['requests']}
    return result


def visible_speed(stats, metadata, now):
    """Apply current quota/auth and time fences to every consumer of a rate."""
    result = dict(stats or {'speed_n': 0, 'speed_tps': None, 'speed_state': 'no_recent_success',
                            'speed_last_success_at': None, 'speed_requests': 0,
                            'speed_window_seconds': RECENT_SECONDS, 'fast_share': None})
    samples = result.pop('_speed_samples', None)
    if samples is not None:
        current = [value for stamp, value in samples if now - RECENT_SECONDS <= stamp <= now]
        result['speed_n'] = len(current)
        if result.get('speed_state') in {'ready', 'insufficient_samples'}:
            result.update(speed_tps=statistics.median(current) if len(current) >= MIN_SAMPLES else None,
                          speed_state='ready' if len(current) >= MIN_SAMPLES else 'insufficient_samples')
    last = result.get('speed_last_success_at')
    if last is None or not now - RECENT_SECONDS <= last <= now:
        result.update(speed_tps=None, speed_state='no_recent_success', speed_n=0)
    # Explicitly absent windows do not mean exhausted. Unknown quota cannot
    # manufacture an exhaustion either. A reported zero does hide the old rate.
    empty = any(metadata.get(kind + '_window_present') is not False
                and type(metadata.get(kind + '_percentage')) in (int, float)
                and math.isfinite(metadata[kind + '_percentage'])
                and metadata[kind + '_percentage'] <= 0 for kind in ('hourly', 'weekly'))
    if empty:
        result.update(speed_tps=None, speed_state='quota_exhausted')
    if (metadata.get('auth_error') is True and
            0 <= now - number(metadata.get('auth_checked_at')) <= 1200):
        result.update(speed_tps=None, speed_state='auth_error')
    return result

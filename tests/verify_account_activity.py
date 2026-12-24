"""Recent measured throughput must never masquerade as health after errors or quota exhaustion."""
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from account_activity import summarize_speeds, visible_speed

NOW = 1800000000
def row(ago, tokens=600, duration=10000, success=1, status=200, error=None, key='a'):
    return {'account_key': key, 'timestamp': NOW-ago, 'output_tokens': tokens,
            'duration_ms': duration, 'success': success, 'http_status': status,
            'error_category': error, 'tier': 'priority'}

healthy = [row(5, 600), row(10, 300), row(20, 900)]
stats = summarize_speeds(healthy, NOW)['a']
assert stats['speed_tps'] == 60 and stats['speed_n'] == 3 and stats['speed_state'] == 'ready'
assert stats['speed_last_success_at'] == NOW-5
assert visible_speed(stats, {}, NOW)['speed_tps'] == 60
mixed = summarize_speeds([row(5),row(299),row(300)],NOW)['a']
assert mixed['speed_tps'] is not None
assert visible_speed(mixed,{},NOW+2)['speed_tps'] is None
assert visible_speed(mixed,{},NOW+2)['speed_n'] == 1
assert '_speed_samples' not in visible_speed(mixed,{},NOW)
# Failed requests may have reported partial output and positive duration. Never sample them.
for failure in (row(0,success=0,status=504,error='network_recovery_exhausted'),
                row(0,success=0,status=499,error='client_cancelled'),
                row(0,success=1,status=503,error='server_is_overloaded')):
    blocked = summarize_speeds([failure,*healthy], NOW)['a']
    assert blocked['speed_tps'] is None and blocked['speed_state'] == 'recent_error'
    assert blocked['speed_n'] == 3
# One current request cannot reanimate an old hour's samples.
old = [row(1),row(301),row(600),row(3600)]
assert summarize_speeds(old, NOW)['a']['speed_state'] == 'insufficient_samples'
assert summarize_speeds([row(301),row(600),row(3600)], NOW)['a']['speed_tps'] is None
assert visible_speed(stats, {}, NOW+301)['speed_state'] == 'no_recent_success'
assert visible_speed(stats, {}, NOW-20)['speed_tps'] is None  # Clock/future data isn't recent evidence.
for quota in ({'hourly_percentage':0}, {'weekly_percentage':0},
              {'hourly_window_present':False,'weekly_percentage':0}):
    assert visible_speed(stats, quota, NOW)['speed_state'] == 'quota_exhausted'
    assert visible_speed(stats, quota, NOW)['speed_tps'] is None
# Explicitly absent windows and unknown quota do not become false exhaustion.
assert visible_speed(stats, {'hourly_window_present':False,'hourly_percentage':0,'weekly_percentage':40}, NOW)['speed_tps'] == 60
assert visible_speed(stats, {'hourly_percentage':None,'weekly_percentage':None}, NOW)['speed_tps'] == 60
assert visible_speed(stats, {'auth_error':True,'auth_checked_at':NOW-2}, NOW)['speed_state'] == 'auth_error'
assert visible_speed(stats, {'auth_error':True,'auth_checked_at':NOW-1300}, NOW)['speed_tps'] == 60
for unusable in ([row(1,199),row(2,199),row(3,199)],
                 [row(1,duration=0),row(2,duration=0),row(3,duration=0)]):
    assert summarize_speeds(unusable, NOW)['a']['speed_tps'] is None
assert visible_speed(None, {}, NOW)['speed_state'] == 'no_recent_success'
assert stats['speed_tps'] == 60  # Display projection never mutates retained facts.
print('PASS recent successful samples, failure/age/quota/auth/future fences, minimum evidence and absent-window semantics')

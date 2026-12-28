"""Worker-local environment controls. Never modifies or caps a shared daemon.

The native app-server API accepts per-thread config, but exposes no per-thread
process-memory limit. A proxy's OS job is not a tool-process job: tools are
children of the shared daemon. Memory-limited workers therefore use the
framework-owned private app-server connection, never the shared daemon.
"""
import os
import re

SENSITIVE_NAME = re.compile(r'KEY|TOKEN|PASSW|CREDENTIAL|SECRET', re.IGNORECASE)
SECRET_PATTERNS = ['*KEY*', '*TOKEN*', '*PASSW*', '*CREDENTIAL*', '*SECRET*']
DEFAULT_PROCESS_MEMORY_BYTES = 24 << 30


def clean_environment(environment=None):
    """Copy names/values without secrets; never edits or returns os.environ.

    Matching is deliberately the same broad, case-insensitive name rule as the
    old ABook runner. This is inheritance hygiene, not a credential sandbox:
    same-user programs may still access user files or an OS credential store.
    """
    environment = os.environ if environment is None else environment
    return {name: value for name, value in environment.items()
            if isinstance(name, str) and isinstance(value, str)
            and not SENSITIVE_NAME.search(name)}


def thread_environment_config(environment=None, include_values=True):
    """A thread/start or thread/resume config override, not proxy/daemon config.

    No daemon variable is inherited: only this already-scrubbed snapshot is
    supplied. The final include-only list also removes any secret values a
    lower configuration layer put in `set` after the ordinary exclusions.
    Login shells are disabled so a profile cannot silently restore credentials.
    These overrides never change approvals, sandbox grants, model or effort.
    """
    safe = clean_environment(environment)
    # An empty include_only means "no allowlist" to Codex. Use an impossible
    # environment-variable name instead when the supplied snapshot is empty.
    names = sorted(safe, key=str.casefold) or ['CLAUDEX_EMPTY_ENVIRONMENT_ONLY']
    return {'shell_environment_policy': {
                'inherit': 'none' if include_values else 'all', 'ignore_default_excludes': False,
                'exclude': list(SECRET_PATTERNS), 'include_only': names,
                'set': safe if include_values else {},
            }, 'allow_login_shell': False}


def validate_memory_limit(limit_bytes):
    if isinstance(limit_bytes, bool) or not isinstance(limit_bytes, int) or not 0 < limit_bytes <= (1 << 63) - 1:
        raise ValueError('Process memory limit must be a positive byte count within signed 64-bit range')


def guard_status(process_memory_bytes=None):
    return {'shell_environment': 'thread-local-scrubbed',
            'sensitive_name_patterns': list(SECRET_PATTERNS),
            'process_memory_limit': 'windows-private-job-per-process-commit' if process_memory_bytes else 'not-enforced-shared-daemon',
            'process_memory_bytes': process_memory_bytes,
            'recommended_process_memory_bytes': DEFAULT_PROCESS_MEMORY_BYTES}

"""On-demand GitHub release checks. Never installs, launches, or requests tokens."""
import json
import math
import os
from pathlib import Path
import re
import tempfile
import threading
import time
from urllib.parse import urlsplit
from urllib.request import build_opener, HTTPRedirectHandler, Request

CURRENT_VERSION = '0.1.32'
REPOSITORY = 'riseongamestudio/Cockdex'
API_URL = 'https://api.github.com/repos/' + REPOSITORY + '/releases?per_page=20'
ASSETS = {'windows_url': 'Cockdex-windows-x64.zip', 'android_url': 'Cockdex-android.apk'}
LEGACY_ASSETS = {'windows_url': 'CodexCockpit-windows-x64.zip', 'android_url': 'CodexCockpit-android.apk'}
_SEMVER = re.compile(r'v?(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?(?:\+([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?\Z')
_ANDROID_VERSION = re.compile(r'(?:Cockdex|CodexCockpit)Android/(\d+\.\d+\.\d+(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?)(?=\s|$)')


def client_update_status(state, user_agent=''):
    """Older loaded phone pages also receive their own platform availability.

    A page can outlive the PC update. Its old JS uses `available` directly, so
    comparing only against the PC would hide an Android update until reload.
    The UA is a display hint, never an authentication or download authority.
    """
    result = dict(state)
    match = _ANDROID_VERSION.search(user_agent[:8192]) if isinstance(user_agent, str) else None
    if match and version(match[1]) is not None:
        result['current'] = match[1]
        if 'android_latest' in result:
            result['latest'] = result['android_latest']
            result['release_url'] = result.get('android_release_url')
        latest = version(result.get('latest'))
        result['available'] = bool(latest and latest > version(match[1]) and result.get('android_url'))
        result['platform'] = 'android'
    return result


def version(value):
    if not isinstance(value, str) or len(value) > 100:
        return None
    match = _SEMVER.fullmatch(value)
    if not match:
        return None
    prerelease = match[4]
    parts = prerelease.split('.') if prerelease else []
    if any(part.isdigit() and len(part) > 1 and part.startswith('0') for part in parts):
        return None
    # Numeric prerelease identifiers sort before text; a stable release sorts last.
    suffix = (1,) if not parts else (0, tuple((0, int(part)) if part.isdigit() else (1, part) for part in parts))
    return (int(match[1]), int(match[2]), int(match[3]), suffix)


def channel(value):
    match = _SEMVER.fullmatch(value) if isinstance(value, str) else None
    return match[4].split('.')[0] if match and match[4] else None


def allowed_url(value, path):
    if not isinstance(value, str) or len(value) > 500:
        return None
    try:
        url = urlsplit(value)
        if (url.scheme == 'https' and url.netloc == 'github.com' and url.path == path
                and not url.query and not url.fragment):
            return value
    except ValueError:
        pass
    return None


def release_info(releases, current=CURRENT_VERSION):
    if not isinstance(releases, list):
        raise ValueError('Invalid release response')
    candidates = []
    for release in releases[:100]:
        if not isinstance(release, dict) or release.get('draft'):
            continue
        tag = release.get('tag_name')
        parsed = version(tag)
        if not parsed or (channel(tag) and channel(tag) != channel(current)):
            continue
        if release.get('prerelease') and not channel(tag):
            continue
        release_url = allowed_url(release.get('html_url'), '/' + REPOSITORY + '/releases/tag/' + tag)
        if not release_url:
            continue
        result = {'latest': tag[1:] if tag.startswith('v') else tag, 'release_url': release_url,
                  'windows_url': None, 'android_url': None}
        assets = release.get('assets', [])
        links = {asset['name']: asset.get('browser_download_url')
                 for asset in assets if isinstance(asset, dict) and isinstance(asset.get('name'), str)
                 and asset.get('state', 'uploaded') == 'uploaded'} if isinstance(assets, list) else {}
        base = '/' + REPOSITORY + '/releases/download/' + tag + '/'
        for key, name in ASSETS.items():
            legacy = LEGACY_ASSETS[key]
            result[key] = allowed_url(links.get(name), base + name) or allowed_url(links.get(legacy), base + legacy)
        candidates.append((parsed, result))
    # A release may be uploaded for only one platform. Select independently so
    # a newer Windows release cannot hide the latest usable Android package.
    result = {'latest': None, 'release_url': None}
    for platform in ('windows', 'android'):
        key = platform + '_url'
        compatible = [candidate for candidate in candidates if candidate[1][key]]
        selected = max(compatible, key=lambda candidate: candidate[0])[1] if compatible else {}
        result[key] = selected.get(key)
        result[platform + '_latest'] = selected.get('latest')
        result[platform + '_release_url'] = selected.get('release_url')
    result['latest'] = result['windows_latest']
    result['release_url'] = result['windows_release_url']
    return result


class _NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        return None


def fetch_releases():
    request = Request(API_URL, headers={'Accept': 'application/vnd.github+json',
                                      'User-Agent': 'Cockdex/' + CURRENT_VERSION})
    with build_opener(_NoRedirect()).open(request, timeout=6) as response:
        if response.geturl() != API_URL:
            raise ValueError('Unexpected release endpoint')
        body = response.read(2 * 1024 * 1024 + 1)
        if len(body) > 2 * 1024 * 1024:
            raise ValueError('Release response too large')
        return json.loads(body)


class UpdateChecker:
    CACHE_SECONDS = 6 * 3600
    FORCE_SECONDS = 60

    def __init__(self, folder=None, current=CURRENT_VERSION, fetcher=fetch_releases, clock=time.time):
        if version(current) is None:
            raise ValueError('Invalid current version')
        self.current, self.fetcher, self.clock = current, fetcher, clock
        self.folder = Path(folder) if folder is not None else None
        self.lock = threading.Lock()
        self._worker = None
        self._attempted_at = None
        self.result = {'current': current, 'latest': None, 'available': False, 'checking': False,
                       'last_checked': None, 'error': '', 'release_url': None,
                       'windows_url': None, 'android_url': None}
        self.result.update(release_info([], current))
        self._restore()

    def _restore(self):
        if self.folder is None:
            return
        try:
            path = self.folder / 'update-check.json'
            if path.stat().st_size > 64 * 1024:
                return
            data = json.loads(path.read_text(encoding='utf-8'))
            checked = data.get('last_checked')
            if (data.get('version') not in (1, 2) or isinstance(checked, bool) or not isinstance(checked, (int, float))
                    or not math.isfinite(checked) or not 0 <= checked <= self.clock() + 60):
                return
            if data['version'] == 1:
                cached = data.get('release')
                if not isinstance(cached, dict):
                    return
                # The old writer used canonical names even for validated legacy
                # URLs. Repair only that exact same-platform fixed-repo pairing.
                assets = cached.get('assets')
                tag = cached.get('tag_name')
                if isinstance(assets, list) and isinstance(tag, str):
                    repaired = []
                    for asset in assets:
                        if isinstance(asset, dict):
                            asset = dict(asset)
                            for key, name in ASSETS.items():
                                legacy = LEGACY_ASSETS[key]
                                path = '/' + REPOSITORY + '/releases/download/' + tag + '/' + legacy
                                if asset.get('name') == name and allowed_url(asset.get('browser_download_url'), path):
                                    asset['name'] = legacy
                        repaired.append(asset)
                    cached = {**cached, 'assets': repaired}
                cached = [cached] if cached else []
            else:
                cached = data.get('releases')
                if not isinstance(cached, list) or len(cached) > 2:
                    return
            selected = release_info(cached, self.current)
            self.result.update(selected, last_checked=checked)
            if data.get('failed') is True:
                self.result['error'] = 'Chưa kiểm tra được cập nhật. Thử lại sau.'
            self.result['available'] = bool(selected['latest'] and version(selected['latest']) > version(self.current)
                                            and selected['windows_url'])
            self._attempted_at = checked
        except (OSError, ValueError, TypeError, AttributeError):
            pass

    def status(self, force=False):
        with self.lock:
            now = self.clock()
            checked = self.result['last_checked']
            due = checked is None or now - checked >= self.CACHE_SECONDS
            permitted = self._attempted_at is None or now - self._attempted_at >= self.FORCE_SECONDS
            if not self.result['checking'] and ((force and permitted) or (not force and due and permitted)):
                self._attempted_at = now
                self.result['checking'] = True
                self._worker = threading.Thread(target=self._check, name='release-check', daemon=True)
                self._worker.start()
            return dict(self.result)

    def _check(self):
        try:
            selected = release_info(self.fetcher(), self.current)
            error = ''
        except Exception:
            selected = None
            error = 'Chưa kiểm tra được cập nhật. Thử lại sau.'
        with self.lock:
            if selected is not None:
                self.result.update(selected)
                self.result['available'] = bool(selected['latest'] and version(selected['latest']) > version(self.current)
                                                and selected['windows_url'])
            self.result.update(checking=False, last_checked=self.clock(), error=error)
            self._save()

    def _save(self):
        if self.folder is None:
            return
        temporary = None
        try:
            self.folder.mkdir(parents=True, exist_ok=True)
            # Persist only the validated GitHub release projection, never HTML,
            # API headers, environment credentials, or an installer executable.
            releases = {}
            for platform in ('windows', 'android'):
                release_url = self.result.get(platform + '_release_url')
                download_url = self.result.get(platform + '_url')
                if not release_url or not download_url:
                    continue
                tag = release_url.rsplit('/', 1)[-1]
                release = releases.setdefault(release_url, {'tag_name': tag, 'html_url': release_url, 'assets': []})
                # Keep the validated filename, including older branded assets.
                release['assets'].append({'name': urlsplit(download_url).path.rsplit('/', 1)[-1],
                                          'browser_download_url': download_url})
            with tempfile.NamedTemporaryFile(mode='w', encoding='utf-8', dir=self.folder,
                                             prefix='.update-', suffix='.tmp', delete=False) as output:
                temporary = output.name
                json.dump({'version': 2, 'last_checked': self.result['last_checked'], 'releases': list(releases.values()),
                           'failed': bool(self.result['error'])},
                          output, separators=(',', ':'), allow_nan=False)
                output.flush()
            os.replace(temporary, self.folder / 'update-check.json')
        except (OSError, ValueError, TypeError):
            pass
        finally:
            if temporary:
                try:
                    os.unlink(temporary)
                except OSError:
                    pass

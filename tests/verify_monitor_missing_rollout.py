"""Missing source lifecycle cannot resurrect cached rows or hide read failures."""
import importlib.util
import json
import os
from pathlib import Path
import sys
import tempfile
import time
from unittest.mock import patch
import uuid

ROOT=Path(__file__).resolve().parents[1]
sys.path.insert(0,str(ROOT/'app'))

with tempfile.TemporaryDirectory() as folder,patch.dict(os.environ,{'LOCALAPPDATA':folder}):
    spec=importlib.util.spec_from_file_location('missing_rollout_test',ROOT/'app/server.py')
    m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m)
    try:
        home=Path(folder);sessions=home/'sessions';sessions.mkdir()
        def rollout(parent,identifier=None):
            identifier=identifier or str(uuid.uuid4());parent.mkdir(parents=True,exist_ok=True)
            path=parent/('rollout-'+identifier+'.jsonl')
            rows=[{'type':'session_meta','payload':{'id':identifier,'originator':'Codex Desktop'}},
                  {'type':'response_item','payload':{'type':'message','role':'user','content':[{'type':'input_text','text':'Keep this real conversation.'}]}}]
            path.write_text(''.join(json.dumps(row)+'\n' for row in rows),encoding='utf-8')
            return path
        source=rollout(sessions/'2020/01/01')
        old=rollout(sessions/'2020/01/02')
        today=rollout(sessions/time.strftime('%Y/%m/%d'))
        monitor=m.Monitor();monitor.start=lambda:None;monitor.logs=lambda _:None
        monitor.session_cache=m.SessionCache(home/'session-cache')
        with patch.object(m,'SESSION_ROOT',sessions),patch.object(m,'active_desktop_rollouts',return_value=(source,old)):
            monitor.refresh('2d')
            assert {source,old,today} <= set(monitor.files), 'Recent SQL activity retains older legitimate Desktop files'
            original=source.read_bytes()
            archive=home/'archived_sessions'/source.name;archive.parent.mkdir();source.rename(archive)
            # The SQL discovery remains stale, while an explicitly selected
            # legitimate archive replacement is also available for this UUID.
            monitor.selected_agent_paths[source]=time.time()+300
            monitor.selected_agent_paths[archive]=time.time()+300
            monitor.refresh('2d')
            assert source not in monitor.files and source not in monitor.selected_agent_paths
            assert {archive,old,today} <= set(monitor.files)
            assert archive.read_bytes()==original and not monitor.warnings
            monitor.refresh('2d')
            assert source not in monitor.files and archive in monitor.files, 'Cached SQL cannot reinsert a missing rollout on the next refresh'
            # Existing source + missing fork base must keep its verified display
            # projection. FileNotFoundError alone does not prove source removal.
            projected=rollout(home/'fork-cache')
            prior=m.Session(projected,projected.stat());prior.read(projected.stat());monitor.files[projected]=prior
            def project(path):
                if path==old:raise FileNotFoundError('Missing inherited base')
                return path
            with patch.object(m.FORK_HISTORY,'project',side_effect=project),patch.object(m.FORK_HISTORY,'last_valid',side_effect=lambda path:projected if path==old else None):
                monitor.refresh('2d')
            assert projected in monitor.files and archive in monitor.files
            assert any('Missing inherited base' in warning for warning in monitor.warnings)
            # Actual access errors remain diagnostic and retain the last known
            # loading/parsed row rather than being classified as archive moves.
            known=m.Session(old,old.stat());known.read(old.stat());monitor.files[old]=known
            path_stat=Path.stat
            def denied(path,*args,**kwargs):
                if path==old:raise PermissionError('Permission denied fixture')
                return path_stat(path,*args,**kwargs)
            with patch.object(Path,'stat',denied),patch.object(m.FORK_HISTORY,'last_valid',return_value=None):
                monitor.refresh('2d')
            assert old in monitor.files and any('Permission denied fixture' in warning for warning in monitor.warnings)
            assert archive in monitor.files and today in monitor.files
        monitor.stop()
        print('PASS missing rollout lifecycle: stale SQL/selected/cache cannot reinsert removed source; valid archive/older Desktop/day sources retained; missing fork dependency preserves verified projection; actual access errors remain visible')
    finally:
        m.NOTIFIER.close()

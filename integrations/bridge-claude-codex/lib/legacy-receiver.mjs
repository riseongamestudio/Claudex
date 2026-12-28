// One-time migration for plugin servers launched before the stdio supervisor.
// Only Claude Desktop on Windows owns this restart contract. Never stop Claude,
// a terminal, another profile, a task host, or a launcher that kept old argv.
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import {spawnSync} from 'node:child_process';
import {HELPER_SCRIPT} from './claude-process.mjs';
import {resolveClaudeSession} from './claude-sessions.mjs';
import {retireEmptyInbox} from './claude-mod-inbox.mjs';
import {ledgerAt,readSession} from './store.mjs';
import {CALL_DEADLINE_MS} from './call-time.mjs';

const plugin = 'bridge-claude-codex';
const read = file => {
  const info=fs.lstatSync(file);
  if (!info.isFile() || info.size > 65536) throw Error('Not a small registration');
  return JSON.parse(fs.readFileSync(file,'utf8'));
};
export function idleOwner(session, address, now=Date.now()) {
  return session.entrypoint === 'claude-desktop' && session.kind === 'interactive' &&
    session.status === 'idle' && Number.isSafeInteger(session.statusUpdatedAt) &&
    session.statusUpdatedAt > 0 && now-session.statusUpdatedAt > CALL_DEADLINE_MS+10000 &&
    session.pid === address.pid && Number.isSafeInteger(session.pid) && session.pid>0 &&
    Number.isSafeInteger(address.owner) && address.owner>0 && address.owner!==session.pid &&
    typeof session.procStart==='string' && /^\d{17,20}$/.test(session.procStart) &&
    typeof address.generation==='string' && /^[a-f0-9-]{36}$/i.test(address.generation);
}
export function beforeLauncher(line, entry, started, firstLauncher) {
  if (!Number.isSafeInteger(started) || !Number.isSafeInteger(firstLauncher) ||
      started<=0 || started>=firstLauncher || typeof line!=='string') return false;
  const match = /^node (?:"([^"]+)"|(\S+)) --plugin-version=1\.2\.[0-7]\+codex\.(\d{17})$/.exec(line);
  if (!match || path.win32.normalize(match[1] ?? match[2]).toLowerCase() !== path.win32.normalize(entry).toLowerCase()) return false;
  const s=match[3], issued=Date.UTC(+s.slice(0,4),+s.slice(4,6)-1,+s.slice(6,8),+s.slice(8,10),+s.slice(10,12),+s.slice(12,14),+s.slice(14));
  return issued>0 && issued<started;
}

// All input travels as data. Hold the exact native process handle through
// final checks so PID reuse cannot retarget termination.
const inspect = String.raw`
$ErrorActionPreference='Stop'
$q=$env:CLAUDEX_IDLE_PROOF|ConvertFrom-Json
$p=Get-Process -Id $q.owner
$parent=Get-Process -Id $q.parent
$null=$p.Handle
if($p.ProcessName -ne 'node' -or $parent.ProcessName -ne 'claude' -or $parent.SessionId -ne $p.SessionId -or $p.SessionId -ne [Diagnostics.Process]::GetCurrentProcess().SessionId){exit 2}
if($parent.StartTime.ToFileTimeUtc().ToString() -cne $q.start -or $p.StartTime -le $parent.StartTime){exit 3}
$w=Get-CimInstance Win32_Process -Filter ("ProcessId="+[int]$q.owner)
if($w.ParentProcessId -ne $q.parent -or $w.ExecutablePath -ne $p.Path){exit 4}
foreach($child in (Get-CimInstance Win32_Process -Filter ("ParentProcessId="+[int]$q.owner))){
 if($child.ExecutablePath -eq (Join-Path $env:SystemRoot 'System32\conhost.exe')){continue}
 if($child.ExecutablePath -eq (Join-Path $env:SystemRoot 'System32\WindowsPowerShell\v1.0\powershell.exe') -and $child.CommandLine -ceq $q.probe){continue}
 exit 5
}
if($p.HasExited -or $parent.HasExited){exit 6}
$time=$p.StartTime.ToFileTimeUtc().ToString()
if($q.commit){
 if($q.time -cne $time -or $w.CommandLine -cne $q.line){exit 7}
 $s=Get-Content -Raw -LiteralPath $q.sessionFile|ConvertFrom-Json
 if($s.status -ne 'idle' -or $s.statusUpdatedAt -ne $q.idle -or $s.sessionId -ne $q.id -or [string]$s.procStart -cne $q.start){exit 8}
 if($p.HasExited -or $parent.HasExited){exit 9}
 Stop-Process -InputObject $p -ErrorAction Stop
 if(!$p.WaitForExit(3000)){exit 10}
}
@{time=$time;started=([DateTimeOffset]$p.StartTime).ToUnixTimeMilliseconds();line=$w.CommandLine}|ConvertTo-Json -Compress
`;
function checkProcess(q) {
  const exe=path.join(process.env.SystemRoot,'System32','WindowsPowerShell','v1.0','powershell.exe');
  const r=spawnSync(exe,['-NoProfile','-NonInteractive','-Command',inspect],{
    encoding:'utf8',windowsHide:true,timeout:8000,env:{...process.env,CLAUDEX_IDLE_PROOF:JSON.stringify({...q,
      probe:'powershell.exe -NoLogo -NoProfile -NonInteractive -Command "'+HELPER_SCRIPT+'"'})}});
  if (r.status!==0) throw Error('Owner unavailable or busy ('+r.status+')');
  return JSON.parse(r.stdout);
}
export async function retireVerified({session,address,entry,cutoff,sessionFile,inspectOwner,ledgerIdle,drain,recheck}) {
  if (!idleOwner(session,address) || !ledgerIdle()) return false;
  const q={parent:session.pid,owner:address.owner,start:session.procStart,sessionFile,id:session.sessionId,idle:session.statusUpdatedAt};
  const proc=inspectOwner(q);
  if (!beforeLauncher(proc.line,entry,proc.started,cutoff) || !recheck() || !ledgerIdle()) return false;
  if (!await drain() || !ledgerIdle()) return false;
  inspectOwner({...q,commit:true,time:proc.time,line:proc.line});
  return true;
}
export async function upgradeIdleReceivers({destination,stateDir},log=()=>{}, {preview=false}={}) {
  if (process.platform!=='win32' || destination!==path.join(os.homedir(),'plugins',plugin) ||
      !fs.existsSync(path.join(destination,'scripts','mcp-launcher.mjs'))) return;
  const profile=process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(),'.claude');
  const registryDir=path.join(profile,'sessions'), directory=path.join(stateDir,'claude-mod-inbox');
  const cache=path.join(profile,'plugins','cache','claude-codex-local',plugin);
  if (!fs.existsSync(cache) || !fs.existsSync(directory)) return;
  const releases=fs.readdirSync(cache).filter(n=>/^1\.2\.8-codex\.\d{17}$/.test(n));
  if (releases.length!==1) return;
  const launch=path.join(cache,releases[0]);
  if (!fs.lstatSync(path.join(launch,'scripts','mcp-launcher.mjs')).isFile()) return;
  // A cache can be copied later. Its new birth time must never make an
  // already supervised server eligible, even when it inherited stale argv.
  const stamp=releases[0].split('.').at(-1);
  const issued=Date.UTC(+stamp.slice(0,4),+stamp.slice(4,6)-1,+stamp.slice(6,8),+stamp.slice(8,10),+stamp.slice(10,12),+stamp.slice(12,14),+stamp.slice(14));
  const cutoff=Math.min(issued,Math.floor(fs.statSync(launch).birthtimeMs));
  for (const name of fs.readdirSync(directory).filter(n=>/^\d+\.json$/.test(n)).slice(0,128)) {
    try {
      const sessionFile=path.join(registryDir,name), inboxFile=path.join(directory,name);
      const session=read(sessionFile),address=read(inboxFile);
      if (!idleOwner(session,address) || name!==session.pid+'.json') continue;
      const endpoint=await resolveClaudeSession(session.sessionId,{stateDir,registryDir});
      if(endpoint.pid!==session.pid || endpoint.procStart!==session.procStart || endpoint.entrypoint!=='claude-desktop') continue;
      const ledgerIdle=()=>{
        try {
          const data=readSession(ledgerAt({stateDir,threadId:'claude:'+session.sessionId}));
          return Object.values(data.messages).every(m=>m.status!=='sending');
        } catch(e){return e.code==='ENOENT';}
      };
      const retired=await retireVerified({session,address,entry:path.join(destination,'scripts','mcp.mjs'),cutoff,sessionFile,
        inspectOwner:checkProcess, ledgerIdle,
        recheck:()=>{const current=read(sessionFile), inbox=read(inboxFile);
          return idleOwner(current,inbox) && current.sessionId===session.sessionId && current.statusUpdatedAt===session.statusUpdatedAt &&
            current.procStart===session.procStart && inbox.owner===address.owner && inbox.generation===address.generation;},
        drain:async()=>{
          if (preview) { log('Eligible legacy bridge PID '+address.owner); return false; }
          await retireEmptyInbox(stateDir,endpoint,address.owner,address.generation);
          return true;
        }});
      if(retired) log('Retired one verified idle legacy bridge. Claude Desktop owns its next connection.');
    } catch (error) { log(preview ? name+' '+error.message.slice(0,100) : 'Skipped an unverified or busy bridge receiver.'); }
  }
}

// Migrate servers launched before the catalog-aware stdio supervisor.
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
export function olderReceiver(line, entry, started, installedAt) {
  if (!Number.isSafeInteger(started) || !Number.isSafeInteger(installedAt) ||
      started<=0 || started>=installedAt || typeof line!=='string') return false;
  const match = /^node (?:"([^"]+)"|(\S+))(?: --plugin-version=1\.2\.(?:[0-9]|1[0-7])\+codex\.(\d{17}))?$/.exec(line);
  if (!match || path.win32.normalize(match[1] ?? match[2]).toLowerCase() !== path.win32.normalize(entry).toLowerCase()) return false;
  if (!match[3]) return true; // fixed entry without a version argument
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
export async function retireVerified({session,address,entry,cutoff,sessionFile,inspectOwner,ledgerIdle,drain,recheck,probe=async()=>true}) {
  if (!idleOwner(session,address) || !ledgerIdle()) return false;
  const q={parent:session.pid,owner:address.owner,start:session.procStart,sessionFile,id:session.sessionId,idle:session.statusUpdatedAt};
  const proc=inspectOwner(q);
  if (!olderReceiver(proc.line,entry,proc.started,cutoff) || !recheck() || !ledgerIdle()) return false;
  if (!await probe() || !recheck() || !ledgerIdle()) return false;
  if (!await drain() || !ledgerIdle()) return false;
  inspectOwner({...q,commit:true,time:proc.time,line:proc.line});
  return true;
}
// Validate the actual installed runtime without opening a chat, publishing a
// caller, or touching the existing receiver. Only a successful discovery is safe.
export async function probeInstalled(destination,version) {
  const script = path.join(destination,'scripts','mcp.mjs');
  const probe = [
    "import {PassThrough} from 'node:stream';",
    "import {pathToFileURL} from 'node:url';",
    "const m=await import(pathToFileURL(process.argv[1]).href);",
    "if(m.runtimeVersion!==process.argv[2])process.exit(2);",
    "await m.prepareMcpRuntime();const input=new PassThrough(),output=new PassThrough();",
    "const work=m.runMcpServer({input,output,env:{}});let text='';",
    "output.on('data',data=>{text+=data;if(text.includes('\\n')&&text.trim().split('\\n').length===2){",
    "const [hello,list]=text.trim().split('\\n').map(x=>JSON.parse(x).result);",
    "if(!hello?.capabilities?.tools||!list?.tools?.some(t=>t.name==='bridge_doctor')||!list.tools.some(t=>t.name==='send_to_codex'))process.exit(3);",
    "input.end();}});",
    "for(const r of [{id:1,method:'initialize',params:{protocolVersion:'2025-11-25',clientInfo:{name:'claude-code',version:'1'}}},{method:'notifications/initialized'},{id:2,method:'tools/list',params:{}}])input.write(JSON.stringify({jsonrpc:'2.0',...r})+'\\n');",
    "await work;console.log('verified')"
  ].join('\n');
  const r=spawnSync(process.execPath,['--input-type=module','-e',probe,script,version],{
    windowsHide:true,timeout:12000,encoding:'utf8',env:{SystemRoot:process.env.SystemRoot,PATH:process.env.PATH}});
  return r.status===0 && r.stdout.trim()==='verified';
}
export async function upgradeIdleReceivers({destination,stateDir},log=()=>{}, {preview=false}={}) {
  if (process.platform!=='win32' || destination!==path.join(os.homedir(),'plugins',plugin) ||
      !fs.existsSync(path.join(destination,'scripts','mcp-launcher.mjs'))) return;
  const profile=process.env.CLAUDE_CONFIG_DIR || path.join(os.homedir(),'.claude');
  const registryDir=path.join(profile,'sessions'), directory=path.join(stateDir,'claude-mod-inbox');
  if (!fs.existsSync(directory)) return;
  const manifest = path.join(destination,'config','plugin-source.json');
  const version = read(manifest).version;
  const stamp = /^\d+\.\d+\.\d+\+codex\.(\d{17})$/.exec(version)?.[1];
  if (!stamp) return;
  const issued=Date.UTC(+stamp.slice(0,4),+stamp.slice(4,6)-1,+stamp.slice(6,8),+stamp.slice(8,10),+stamp.slice(10,12),+stamp.slice(12,14),+stamp.slice(14));
  const cutoff=Math.min(issued,Math.floor(fs.statSync(manifest).birthtimeMs));
  let tested=false;
  for (const name of fs.readdirSync(directory).filter(n=>/^\d+\.json$/.test(n)).slice(0,128)) {
    try {
      const sessionFile=path.join(registryDir,name), inboxFile=path.join(directory,name);
      const session=read(sessionFile),address=read(inboxFile);
      // Catalog-aware launchers own their own handshake. A legacy process
      // cannot have loaded this build before it existed. Old argv alone is
      // never version evidence, as Claude can reuse a launch command.
      if (address.catalogReconnect === true || !idleOwner(session,address) || name!==session.pid+'.json') continue;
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
        probe:async()=>{
          if (!tested) {
            if (!await probeInstalled(destination,version)) throw Error('Candidate failed discovery');
            tested=true;
          }
          return read(manifest).version===version;
        },
        drain:async()=>{
          if (preview) { log('Eligible legacy bridge PID '+address.owner); return false; }
          await retireEmptyInbox(stateDir,endpoint,address.owner,address.generation);
          return true;
        }});
      if(retired) log('Retired one verified idle legacy bridge. Claude Desktop owns its next connection.');
    } catch (error) { log(preview ? name+' '+error.message.slice(0,100) : 'Skipped an unverified or busy bridge receiver.'); }
  }
}

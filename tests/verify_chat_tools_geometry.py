"""Native WebView2 geometry of shared conversation/tool layouts; no user data."""
from pathlib import Path
import json,tempfile,threading,time
import webview
ROOT=Path(__file__).resolve().parents[1]
css='\n'.join((ROOT/'app'/p).read_text('utf-8') for p in ['control.css','chat-shell.css','chat-controls.css'])
message='Long collaborator report with complete content and correctly wrapped lines. '*70
rows=''.join('<tr>'+''.join('<td data-label="'+label+'">'+value+'</td>' for label,value in [('Thời gian','13/12/2026 15:00'),('Tài khoản','ACCOUNT_'+str(i)),('Model','LongNativeModelNameWithoutNaturalBreaks12345'),('Token','30<small class="request-field-detail">Vào: 20 · Ra: 10 · Cache: 5</small>'),('Độ trễ','120ms'),('Trạng thái / lỗi','Synthetic full error that must remain readable and wrap across narrow viewports')])+'</tr>' for i in range(60))
html='<!doctype html><meta charset="utf-8"><style>'+css+'''body{margin:0;--app-height:100dvh;--panel:#222;--surface:#333;--text:#eee;--border:#555;--muted:#aaa;--bubble:#444}.fixture-feed{display:flex;flex-direction:column;padding:16px;gap:16px}.chat-collaborator-source{font-size:11px}.chat-collaborator-body{font-size:16px;line-height:1.7}.shell-agents-dialog{padding:18px}.settings-heading{display:flex;align-items:center;margin:0 0 8px}.settings-heading h2{margin:0;font-size:18px}</style>
<section class="fixture-feed"><article id="folded" class="chat-message collaborator chat-prompt"><div class="chat-collaborator-source"><a>Agent · Faraday</a><button class="chat-collaborator-toggle" aria-expanded="false">⌄</button></div><div class="chat-collaborator-body collaborator-clamped">'''+message+'''</div></article>
<article id="expanded" class="chat-message collaborator chat-prompt"><div class="chat-collaborator-source"><a>Chat · Cockdex</a><button class="chat-collaborator-toggle" aria-expanded="true">⌃</button></div><div class="chat-collaborator-body">'''+message+'''</div></article><div class="control-agent-parent-route"><a>Qua Cockdex</a></div></section>
<dialog class="shell-settings-dialog shell-agents-dialog"><div class="settings-heading"><h2>Trạng thái hội thoại</h2></div><div class="shell-action-tabs"><button>Thông tin</button><button>Agent</button><button>Hẹn giờ</button><button>Yêu cầu</button></div><section role="tabpanel"><div class="shell-request-history"><div class="table-wrap"><table><tbody>'''+rows+'''</tbody></table></div><div class="pager"><span>1–60 /120</span><button>Trước</button><button>Sau</button></div></div></section></dialog>'''
results=[];errors=[]
def inspect(window):
 try:
  time.sleep(.2)
  report=window.evaluate_js('''(()=>{const rect=e=>{const r=e.getBoundingClientRect();return{x:r.x,y:r.y,w:r.width,h:r.height,b:r.bottom}};const read=id=>{const a=document.getElementById(id),b=a.querySelector('.chat-collaborator-body'),h=a.querySelector('.chat-collaborator-source'),t=h.querySelector('button'),s=getComputedStyle(a);return{article:rect(a),body:rect(b),header:rect(h),toggle:rect(t),lineHeight:parseFloat(getComputedStyle(b).lineHeight),overflow:getComputedStyle(b).overflowY,maxHeight:getComputedStyle(b).maxHeight,padding:s.padding,background:s.backgroundColor,radius:s.borderRadius,scrollHeight:b.scrollHeight,clientHeight:b.clientHeight}};const folded=read('folded'),expanded=read('expanded'),route=document.querySelector('.control-agent-parent-route');const dialog=document.querySelector('dialog');dialog.showModal();const panel=dialog.querySelector('[role=tabpanel]'),header=rect(dialog.querySelector('.settings-heading')),tabs=rect(dialog.querySelector('.shell-action-tabs'));panel.scrollTop=panel.scrollHeight;return{width:innerWidth,height:innerHeight,folded,expanded,route:rect(route),panel:{overflowX:panel.scrollWidth-panel.clientWidth,scrollTop:panel.scrollTop,scrollHeight:panel.scrollHeight,clientHeight:panel.clientHeight},header,tabs,headerAfter:rect(dialog.querySelector('.settings-heading')),tabsAfter:rect(dialog.querySelector('.shell-action-tabs')),dialog:rect(dialog)};})()''')
  f=report['folded'];e=report['expanded'];assert f['body']['h']<=f['lineHeight']*2+1 and f['body']['h']>f['lineHeight']*1.5,report
  assert f['toggle']['y']>=f['header']['y']-1 and f['toggle']['b']<=f['header']['b']+1,report
  assert f['body']['y']>=f['header']['b']-1 and f['article']['h']<f['header']['h']+f['lineHeight']*2+10,report
  assert e['overflow']=='visible' and e['maxHeight']=='none' and e['body']['h']>400 and abs(e['scrollHeight']-e['clientHeight'])<2,report
  assert f['padding']=='0px' and f['radius']=='0px' and f['background']=='rgba(0, 0, 0, 0)',report
  assert report['route']['h']<30 and report['panel']['overflowX']<=1 and report['panel']['scrollTop']>500,report
  assert report['header']==report['headerAfter'] and report['tabs']==report['tabsAfter'],report
  results.append(report)
 except Exception as e:errors.append(repr(e))
 finally:window.destroy()
for width,height in [(374,900),(420,900),(1024,900)]:
 window=webview.create_window('Conversation layout geometry fixture',html=html,width=width,height=height,hidden=True)
 window.events.loaded+=lambda window=window:threading.Thread(target=inspect,args=(window,),daemon=True).start()
with tempfile.TemporaryDirectory(prefix='chat-tools-geometry-',ignore_cleanup_errors=True) as profile:webview.start(gui='edgechromium',private_mode=True,storage_path=profile)
assert not errors,errors
assert len(results)==3,results
print('PASS two-line header fold/freeflow expanded, transparent incoming, compact route, bounded status panels/scroll/header and no horizontal overflow at '+str([r['width'] for r in results]))
print(json.dumps(results,indent=2))

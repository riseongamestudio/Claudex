"""Narrow WebView2 geometry for account latest-request/source labels."""
from pathlib import Path
import threading, tempfile, time
import webview

ROOT=Path(__file__).resolve().parents[1]
css=(ROOT/'app/accounts.css').read_text('utf-8')
html='''<!doctype html><meta charset="utf-8"><style>'''+css+'''html,body{margin:0;background:#202124;color:#eee;font:14px Segoe UI}.accounts-workspace{width:100%;padding:12px;box-sizing:border-box}.account-table{width:100%;box-sizing:border-box}.account-item{width:100%;box-sizing:border-box}.account-name{overflow-wrap:anywhere}.account-request-dialog{width:100%}</style><main class="accounts-workspace"><div class="account-table" data-account-view="cards"><div class="accounts-items"><article class="account-item"><div class="account-identity"><div class="account-name">account@example.com</div><div class="account-tools"><button class="account-history-button" title="Yêu cầu cuối 14/12/2026 · cũ">Yêu cầu cuối · 503 upstream_error</button><details class="account-row-details"><summary>Chi tiết</summary><p>Yêu cầu cuối: 503 upstream_error · 14/12/2026 12:00</p></details></div></div><div class="account-hourly"><span class="account-field-label">5h còn</span><div class="account-quota"><span>596%</span><div class="quota-track"><div class="quota-fill"></div></div></div></div><div class="account-weekly"><span class="account-field-label">Tuần còn</span><div class="account-quota"><span>85%</span><div class="quota-track"><div class="quota-fill"></div></div></div></div><div class="account-speed" title="Request gần nhất lỗi"><span class="account-field-label">Tốc độ</span><span>—</span></div><div class="account-auth"><span class="account-field-label">Đăng nhập</span><span>Đã đăng nhập</span></div></article></div></div><dialog class="account-history-dialog" open><div class="account-history-head"><h2>Yêu cầu · account@example.com</h2></div><div class="account-history-body"><article class="account-request error"><div class="account-request-title"><strong>gpt-6.1-sol</strong><time>14/12/2026 12:00</time></div><div class="account-request-source"><a href="#s=00000000-0000-0000-0000-000000000001">Agent · A very long source chat title that must wrap inside the dialog instead of widening it</a></div><p>503 · upstream_error</p></article></div></dialog></main>'''
results=[];errors=[]
def inspect(window):
 try:
  time.sleep(.15)
  r=window.evaluate_js('''(()=>{const root=document.querySelector('.accounts-workspace'),row=document.querySelector('.account-item'),dialog=document.querySelector('dialog'),source=document.querySelector('.account-request-source'),button=document.querySelector('.account-history-button'),rect=e=>{const x=e.getBoundingClientRect();return{x:x.x,y:x.y,w:x.width,h:x.height,r:x.right,b:x.bottom}};return{width:innerWidth,height:innerHeight,root:rect(root),row:rect(row),dialog:rect(dialog),source:rect(source),button:rect(button),bodyScroll:document.documentElement.scrollWidth,viewport:innerWidth,sourceText:source.textContent,buttonText:button.textContent}})()''')
  assert r['bodyScroll']<=r['viewport']+1,r
  assert r['source']['r']<=r['dialog']['r']+1 and r['source']['x']>=r['dialog']['x']-1,r
  assert r['button']['r']<=r['row']['r']+1,r
  results.append(r)
 except Exception as e:errors.append(repr(e))
 finally:window.destroy()
for width,height in [(360,640),(430,700),(900,700)]:
 w=webview.create_window('Account request geometry',html=html,width=width,height=height,hidden=True)
 w.events.loaded+=lambda window=w:threading.Thread(target=inspect,args=(window,),daemon=True).start()
with tempfile.TemporaryDirectory(prefix='accounts-request-',ignore_cleanup_errors=True) as p:webview.start(gui='edgechromium',private_mode=True,storage_path=p)
assert not errors,errors
assert len(results)==3,results
print('PASS actual WebView2 account latest request/source geometry at narrow and desktop widths')

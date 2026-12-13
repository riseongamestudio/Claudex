from pathlib import Path
import webview,tempfile,re,time,json,traceback
root=Path(__file__).resolve().parents[1]/'app'
html=(root/'index.html').read_text(encoding='utf8')
html=html[:html.index('<script src="/form-fields.js"')]
html=re.sub(r'<link[^>]*href="/([^"]+\.css)"[^>]*>',lambda m:'<style>'+(root/m[1]).read_text(encoding='utf8')+'</style>',html)
html+='<script>startMonitor=function(){}; window.qaRender=renderUnit;</script></body></html>'
w=webview.create_window('Cockdex layout QA',html=html,width=375,height=770,min_size=(300,400),x=-12000,y=-12000)
results=[]
def run():
 try:
  w.evaluate_js("""document.body.innerHTML='<div class="shell-chat-search-host"><div class="chat-search-bar" hidden></div></div><div id="probe" style="width:255px"></div><div class="control-composer" style="width:320px"><div class="control-attachment-preview"><span class="control-attachment"><button class="control-attachment-open"></button><button class="control-attachment-remove">×</button></span></div><textarea>Draft</textarea></div>';
  window.errors=[];window.addEventListener('error',e=>errors.push(e.message));
  window.report=document.querySelector('#probe');
  for(const [i,text] of ['Wrapped text in a narrow chat. Wrapped text in a narrow chat. Wrapped text in a narrow chat. Wrapped text in a narrow chat. Wrapped text in a narrow chat. Wrapped text in a narrow chat. ','OK','one\\ntwo\\nthree'].entries()){
  report.append(qaRender({kind:'collaborator',message_source:'native_agent',source_title:'Descartes',text,sequence:i+1},'00000000-0000-0000-0000-000000000001','detail'))}
  window.metrics=()=>Array.from(report.children,a=>{const b=a.querySelector('.chat-collaborator-body');return [!!a.querySelector('.chat-collaborator-toggle'),b.clientHeight,b.scrollHeight,b.classList.contains('collaborator-clamped')]});""")
  time.sleep(.5)
  m=w.evaluate_js("metrics()");print(m,flush=True)
  bounds=w.evaluate_js("""(()=>{const rect=s=>document.querySelector(s).getBoundingClientRect(),x=rect('.control-attachment-remove'),p=rect('.control-attachment-preview');return [innerWidth,x.top-p.top,p.right-x.right,p.bottom-x.bottom,x.left-p.left]})()""")
  assert min(bounds[1:])>=0,bounds
  assert m[0][0] and m[0][3] and m[0][1]<m[0][2] and not m[1][0] and m[2][0]
  w.evaluate_js("report.querySelector('.chat-collaborator-toggle').click()")
  time.sleep(.2)
  assert w.evaluate_js("metrics()[0][1]>100 && !metrics()[0][3]")
  w.evaluate_js("report.querySelector('.chat-collaborator-toggle').click();document.querySelector('.chat-search-bar').hidden=false")
  time.sleep(.2)
  assert w.evaluate_js("metrics()[0][3] && !document.querySelector('.control-composer').offsetHeight")
  w.evaluate_js("document.querySelector('.chat-search-bar').hidden=true;report.style.width='1800px'")
  time.sleep(.2)
  assert w.evaluate_js("!metrics()[0][0] && !metrics()[0][3]")
  w.evaluate_js("report.style.width='255px'")
  time.sleep(.2)
  assert w.evaluate_js("metrics()[0][0] && metrics()[0][3]")
  assert w.evaluate_js("document.querySelector('.control-composer').offsetHeight>0 && document.querySelector('textarea').value==='Draft' && !errors.length")
  results.append(True)
 except Exception:traceback.print_exc()
 finally:w.destroy()
with tempfile.TemporaryDirectory(prefix='cockdex-layout-',ignore_cleanup_errors=True) as profile:
 webview.start(run,gui='edgechromium',private_mode=True,storage_path=profile)
assert results

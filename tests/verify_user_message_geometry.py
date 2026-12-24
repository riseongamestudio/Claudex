"""Use the actual renderer and CSS in WebView2 to check fold height changes."""
from pathlib import Path
import json,re,tempfile,threading,time
import webview
ROOT=Path(__file__).resolve().parents[1]
source=(ROOT/'app/index.html').read_text('utf-8')
css=re.search(r'<style>(.*?)</style>',source,re.S).group(1)+(ROOT/'app/chat-shell.css').read_text('utf-8')
code=source.split('// CHAT_START:',1)[1].split('// CHAT_END',1)[0]
code='// CHAT_START:'+code
setup='''function node(tag,text,cls){const n=document.createElement(tag);if(text!==undefined)n.textContent=text;if(cls)n.className=cls;return n;}'''
long='Đây là đoạn người dùng gửi để kiểm tra nút gấp và mở phải thay đổi độ cao thật. '*6
annotations='# Response annotations:\n<response-annotations>\n'+json.dumps([{'text':'Nội dung đã chọn','annotation':'Đây là phản hồi trực tiếp của người dùng.'}],ensure_ascii=False)+'\n</response-annotations>\n\n## My request:\nTiếp tục làm.'
script=setup+code+'''\nconst feed=document.getElementById('feed');
const add=(id,text,sequence)=>{const article=renderUnit({kind:'user',text,sequence},'fixture','detail');article.id=id;feed.append(article);return article;};
add('short','Tin nhắn ngắn.',1);add('long','''+json.dumps(long,ensure_ascii=False)+''',2);add('annotation','''+json.dumps(annotations,ensure_ascii=False)+''',3);
'''
html='<!doctype html><meta charset="utf-8"><style>'+css+'''body{margin:0;padding:12px;height:auto!important;overflow:auto!important}.chat-feed{width:min(100%,700px);margin:auto}.chat-message{flex:none}.chat-message.user{width:88%;box-sizing:border-box}</style><section class="chat-feed" id="feed"></section><script>'''+script.replace('</script','<\/script')+'</script>'
results=[];errors=[]
def inspect(window):
 try:
  time.sleep(.3)
  report=window.evaluate_js('''(()=>{const long=document.getElementById('long'),short=document.getElementById('short'),body=long.querySelector('.chat-markdown'),toggle=long.querySelector('.more-button'),rect=e=>{const r=e.getBoundingClientRect();return{x:r.x,y:r.y,w:r.width,h:r.height,r:r.right,b:r.bottom}};if(!toggle)return{error:'Missing actual overflow toggle',long:rect(long),body:rect(body),scroll:body.scrollHeight,line:getComputedStyle(body).lineHeight};const before={article:rect(long),body:rect(body),line:parseFloat(getComputedStyle(body).lineHeight),clamp:getComputedStyle(body).webkitLineClamp};toggle.click();return{before,after:{article:rect(long),body:rect(body),expanded:toggle.getAttribute('aria-expanded')},shortHasToggle:!!short.querySelector('.more-button'),annotationText:document.getElementById('annotation').textContent,quote:document.querySelector('.chat-annotation-quote').textContent,width:innerWidth,scrollWidth:document.documentElement.scrollWidth};})()''')
  assert 'error' not in report,report
  before,after=report['before'],report['after']
  assert before['clamp']=='2' and before['body']['h']<=2*before['line']+2,report
  assert after['body']['h']>before['body']['h']+before['line'] and after['article']['h']>before['article']['h']+before['line'],report
  assert after['expanded']=='true' and not report['shortHasToggle'],report
  assert report['quote']=='Nội dung đã chọn' and 'Response annotations' not in report['annotationText'],report
  assert report['scrollWidth']<=report['width']+1,report
  results.append(report)
 except Exception as e:errors.append(repr(e))
 finally:window.destroy()
for width,height in [(374,840),(900,900)]:
 w=webview.create_window('User message geometry fixture',html=html,width=width,height=height,hidden=True)
 w.events.loaded+=lambda window=w:threading.Thread(target=inspect,args=(window,),daemon=True).start()
with tempfile.TemporaryDirectory(prefix='user-message-geometry-',ignore_cleanup_errors=True) as p:webview.start(gui='edgechromium',private_mode=True,storage_path=p)
assert not errors,errors
assert len(results)==2,results
print('PASS actual WebView2 user message: two-line collapsed body, expanded height grows, short no-toggle, annotation presentation and no horizontal overflow')
print(json.dumps(results,indent=2))

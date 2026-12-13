"""Actual hidden WebView2 layout: center image rows, preserve left-aligned text."""
import base64
import json
from pathlib import Path
import tempfile
import threading
import time

import webview

app = Path(__file__).resolve().parents[1] / 'app'
styles = '\n'.join((app / name).read_text(encoding='utf-8') for name in ('control.css', 'chat-shell.css', 'chat-controls.css'))
svg = base64.b64encode(b'<svg xmlns="http://www.w3.org/2000/svg" width="120" height="90"><rect width="120" height="90" fill="orange"/></svg>').decode()
image = '<img width="120" height="90" src="data:image/svg+xml;base64,' + svg + '" alt="Fixture image">'
html = '<!doctype html><meta charset="utf-8"><style>' + styles + '''
body{margin:0;background:#222;color:#eee;--bubble:#333;--border:#555;--text:#eee}
.fixture{display:flex;flex-direction:column;width:100%;padding:16px;box-sizing:border-box}
.fixture>.chat-message,.fixture>.control-message{width:min(360px,90%);box-sizing:border-box;margin:12px 0 12px auto}
</style><section class="fixture">
<article id="readonly" class="chat-message user"><div class="chat-images"><button class="chat-image">''' + image + '''</button></div><div class="chat-markdown"><p>Text remains left aligned below the centered image.</p></div></article>
<article id="owned" class="control-message user"><div class="control-outgoing-images">''' + image + '''</div><div class="control-outgoing-text">Text remains left aligned below the centered image.</div></article>
<article id="incoming" class="chat-message collaborator chat-prompt"><div class="chat-collaborator-source">Agent</div><div class="control-outgoing-images">''' + image + '''</div><div class="chat-markdown"><p>Text remains left aligned below the centered image.</p></div></article>
<article id="multiple" class="chat-message user"><div class="chat-images"><button class="chat-image">''' + image + '''</button><button class="chat-image">''' + image + '''</button></div><div class="chat-markdown"><p>Text remains left aligned below the centered image row.</p></div></article>
</section><section id="automation-fixture" style="display:flex;flex-direction:column;width:100%">
<article class="chat-message user chat-automation chat-prompt">Incoming timer request</article>
<article class="chat-message assistant chat-automation">Assistant timer response</article>
</section><section id="footer-fixture" class="control-main" style="height:600px;flex:none">
<div class="control-timeline">Visible messages</div>
<div class="control-chat-tools"><div class="cockdex-chat-controls"><div class="cc-toolbar"><button style="height:32px">Model control</button></div></div></div>
<form class="control-composer"><textarea aria-label="Fixture composer"></textarea><button>Send</button></form>
</section><section id="compact-footer" class="control-main" style="width:360px;max-width:100%;height:600px;flex:none">
<div class="control-timeline">Visible compact messages</div>
<div class="control-chat-tools"><div class="cockdex-chat-controls"><div class="cc-toolbar">
<label class="cc-field"><span>Model</span><select aria-label="Model"><option>Native A</option></select></label>
<label class="cc-field"><span>Effort</span><select aria-label="Effort"><option>low</option></select></label>
<button class="cc-icon-button">◷</button><button class="cc-icon-button">◎</button><details class="cc-commands"><summary class="cc-icon-button">/</summary></details><button class="cc-icon-button">↻</button>
</div></div></div><form class="control-composer"><textarea aria-label="Compact fixture composer"></textarea></form>
</section>'''
results, errors = [], []


def run(window, portrait):
    try:
        for _ in range(1):
            time.sleep(.25)
            report = window.evaluate_js('''(()=>({width:innerWidth,height:innerHeight,compact:(()=>{const f=document.querySelector('#compact-footer'),tools=f.querySelector('.control-chat-tools'),bar=tools.querySelector('.cc-toolbar'),children=[...bar.children].map(e=>e.getBoundingClientRect());return{width:f.clientWidth,timeline:f.querySelector('.control-timeline').clientHeight,overflow:f.scrollWidth-f.clientWidth,barOverflow:bar.scrollWidth-bar.clientWidth,paddingLeft:parseFloat(getComputedStyle(tools).paddingLeft),paddingRight:parseFloat(getComputedStyle(tools).paddingRight),rowSpread:Math.max(...children.map(r=>r.bottom))-Math.min(...children.map(r=>r.bottom))};})(),automation:[...document.querySelectorAll('#automation-fixture>article')].map(e=>({left:e.getBoundingClientRect().left,width:e.getBoundingClientRect().width,align:getComputedStyle(e).alignSelf})),footer:{timeline:document.querySelector('#footer-fixture .control-timeline').getBoundingClientRect().height,tools:document.querySelector('#footer-fixture .control-chat-tools').getBoundingClientRect().height},rows:[...document.querySelectorAll('.fixture>article')].map(bubble=>{
              const image=bubble.querySelector('img'),row=image.parentElement.closest('.chat-images,.control-outgoing-images'),text=bubble.querySelector('.chat-markdown,.control-outgoing-text');
              const boxes=[...row.querySelectorAll('img')].map(i=>i.getBoundingClientRect()),i=boxes[0],r=row.getBoundingClientRect(),t=text.getBoundingClientRect();
              const rows=new Map();for(const b of boxes){const y=Math.round(b.top),range=rows.get(y)||[b.left,b.right];rows.set(y,[Math.min(range[0],b.left),Math.max(range[1],b.right)]);}
              return {id:bubble.id,imageLoaded:[...row.querySelectorAll('img')].every(i=>i.complete&&i.naturalWidth>0),centerError:Math.max(...[...rows.values()].map(([left,right])=>Math.abs((left+right-r.left-r.right)/2))),below:t.top>=Math.max(...boxes.map(b=>b.bottom)),leftAligned:getComputedStyle(text).textAlign!=='center',rowWidth:r.width,imageWidth:i.width};
            })}))()''')
            assert (report['height'] > report['width']) == portrait, report
            assert report['footer']['timeline'] > 300 and report['footer']['tools'] < 100, report
            compact = report['compact']
            assert compact['overflow'] <= 1 and compact['barOverflow'] <= 1 and compact['timeline'] > 300, report
            if report['width'] <= 600:
                assert compact['rowSpread'] < 1, report
            assert compact['paddingLeft'] == compact['paddingRight'] == (12 if report['width'] <= 760 else 18), report
            incoming, response = report['automation']
            assert incoming['align'] in ('flex-end', 'flow-end') and incoming['left'] > response['left'], report
            assert response['align'] == 'stretch', report
            for row in report['rows']:
                assert row['imageLoaded'] and row['centerError'] < 1, report
                assert row['below'] and row['leftAligned'], report
                assert row['rowWidth'] > row['imageWidth'] + 20, report
            results.append(report)
    except Exception as error:
        errors.append(repr(error))
    finally:
        window.destroy()


for width, height in ((1024, 900), (420, 900), (374, 900), (900, 420)):
    window = webview.create_window('Message image geometry fixture', html=html, width=width, height=height, hidden=True)
    window.events.loaded += lambda window=window, portrait=height > width: threading.Thread(target=run, args=(window, portrait), daemon=True).start()
with tempfile.TemporaryDirectory(prefix='message-image-geometry-', ignore_cleanup_errors=True) as profile:
    webview.start(gui='edgechromium', private_mode=True, storage_path=profile)
assert not errors, errors
assert len(results) == 4, results
print('PASS image row centers within readonly, owned and typed incoming bubbles; text remains left aligned below. Actual client widths: ' + str([r['width'] for r in results]))
print(json.dumps(results, indent=2))

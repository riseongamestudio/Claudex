"""Measure the complete Accounts/Overview options strip in an isolated hidden WebView2."""
import json
from pathlib import Path
import re
import tempfile
import threading
import time

import webview

APP = Path(__file__).resolve().parents[1] / 'app'
source = (APP / 'index.html').read_text(encoding='utf-8')
inline = next(script for script in re.findall(r'<script>(.*?)</script>', source, re.S) if '// PURE_START:' in script)
html = re.sub(r'<script\b[^>]*>.*?</script>', '', source, flags=re.S)
for file in ('chat-filters.css', 'control.css', 'accounts.css', 'chat-shell.css', 'view-options.css'):
    html = html.replace(f'<link rel="stylesheet" href="/{file}">', '<style>' + (APP / file).read_text(encoding='utf-8') + '</style>')
stub = """
window.monitorControl={owns:()=>false,getState:()=>({threads:[],pending:[]}),embed(){}};
startMonitor=function(){applyView();readHash();};refresh=async()=>{};
window.OptionsTest={setPage,settings};
"""
script = inline + '\n' + stub
for file in ('view-options.js', 'accounts.js', 'chat-filters.js', 'chat-shell.js'):
    script += '\n' + (APP / file).read_text(encoding='utf-8')
script += """
lastData={now:Date.now()/1000,accounts:[{key:'a',registered:true,account:'Alpha',workspace:'Studio',plan:'TEAM',hourly_percentage:80,weekly_percentage:70}],pool_health:{},sessions:[{id:'00000000-0000-0000-0000-000000000001',title:'Fixture',status:'idle',last_activity:Date.now()/1000,cwd:'D:/Project',current_account_key:'a',account_keys:['a']}]};
window.chatShell.update(lastData);
"""
html += '<script>' + script + '</script>'
window = webview.create_window('Shared options layout fixture', html=html, width=1280, height=880, hidden=True)
results, errors = [], []


def run():
    try:
        for width in (1280, 420, 360):
            window.resize(width, 880)
            time.sleep(.25)
            for page in ('overview', 'accounts'):
                window.evaluate_js('OptionsTest.setPage(' + json.dumps(page) + ');')
                time.sleep(.2)
                value = window.evaluate_js("""((page)=>{
                  const host=document.querySelector(page==='overview'?'.overview-toolbar':'.accounts-options-host');
                  const root=host.querySelector('.view-options'),box=host.getBoundingClientRect();
                  const fields=[...root.children].filter(n=>!n.hidden&&getComputedStyle(n).display!=='none');
                  return {page,width:innerWidth,mobile:matchMedia('(max-width:760px)').matches,
                    height:box.height,rootHeight:root.getBoundingClientRect().height,
                    overflow:host.scrollWidth>host.clientWidth+1,
                    inline:fields.map(n=>n.className),viewTag:root.querySelector('.view-options-view select')?.tagName,
                    wrapped:new Set(fields.map(n=>Math.round(n.getBoundingClientRect().top))).size>1,
                    leaked:!!host.querySelector('.search,#status,#group,#window,#source')};
                })(""" + json.dumps(page) + ')')
                assert value['viewTag'] == 'SELECT', value
                assert not value['overflow'] and not value['leaked'], value
                if value['mobile']:
                    assert value['height'] <= 52 and value['rootHeight'] <= 40, value
                    assert not value['wrapped'], value
                    assert len(value['inline']) == 2, value
                results.append(value)
        window.evaluate_js("""OptionsTest.setPage('overview');document.querySelector('.overview-toolbar .view-options-filter').click();""")
        time.sleep(.2)
        sheet = window.evaluate_js("""(()=>{const p=[...document.querySelectorAll('.view-options-panel')].find(n=>n.open);for(const a of p.getAnimations())a.finish();const b=p.getBoundingClientRect();return {open:!!p,left:b.left,right:b.right,bottom:b.bottom,width:innerWidth,height:innerHeight,hasSearch:!!p.querySelector('#search'),hasGroup:!!p.querySelector('#group'),identityVisible:getComputedStyle(p.querySelector('.chat-filter-fields')).display};})()""")
        assert sheet['open'] and sheet['left'] >= -1 and sheet['right'] <= sheet['width'] + 1, sheet
        assert abs(sheet['bottom'] - sheet['height']) < 2, sheet
        assert sheet['hasSearch'] and sheet['hasGroup'] and sheet['identityVisible'] == 'grid', sheet
    except Exception as error:
        errors.append(repr(error))
    finally:
        window.destroy()


window.events.loaded += lambda: threading.Thread(target=run, daemon=True).start()
with tempfile.TemporaryDirectory(prefix='view-options-layout-', ignore_cleanup_errors=True) as profile:
    webview.start(gui='edgechromium', private_mode=True, storage_path=profile)
assert not errors, errors
assert len(results) == 6, results
print('PASS shared options geometry: same native controls, no overflow, entire mobile strip <=52px, advanced fields in bottom sheet.')
print(json.dumps(results, indent=2))

"""WebView2 geometry for the sidebar's loading row; synthetic content only."""
from pathlib import Path
import json
import re
import tempfile
import threading
import time

import webview

ROOT = Path(__file__).resolve().parents[1]
source = (ROOT / 'app/index.html').read_text('utf-8')
base_css = re.search(r'<style>(.*?)</style>', source, re.S).group(1)
shell_css = (ROOT / 'app/chat-shell.css').read_text('utf-8')
html = '''<!doctype html><meta charset="utf-8"><style>''' + base_css + shell_css + '''
body{margin:0}.app-sidebar{position:relative;inset:auto;transform:none;width:100%;height:100dvh}
.app-shell{display:block;width:260px;height:100dvh}.fixture-title{flex:none;padding:9px 11px}
</style><div class="app-shell sidebar-open"><aside class="app-sidebar">
<div class="fixture-title">Các cuộc trò chuyện</div><div class="collection" id="collection"></div>
<div class="sidebar-bottom"><div class="metrics"><div class="metric"><span class="metric-label">Tổng tuần còn</span><div class="metric-value"><b>1.662%</b></div></div><div class="metric"><span class="metric-label">Tổng 5h dùng được</span><div class="metric-value"><b>596%</b></div></div><div class="metric"><span class="metric-label">Tiêu hao 5h</span><div class="metric-value"><b>533,57%/giờ</b></div></div><div class="metric"><span class="metric-label">Tài khoản lỗi auth</span><div class="metric-value"><b>0</b></div></div></div></div>
<div class="load-status" id="load-status" role="status"><i class="spinner"></i><span id="load-label">Đang đọc 37/186 phiên</span></div>
<progress class="load-progress" id="load-progress"></progress></aside></div>'''

results, errors = [], []

def inspect(window):
    try:
        time.sleep(.1)
        report = window.evaluate_js('''(()=>{
 const list=document.getElementById('collection'),status=document.getElementById('load-status'),label=document.getElementById('load-label'),footer=document.querySelector('.sidebar-bottom');
 list.innerHTML=Array.from({length:60},(_,i)=>'<button class="chat-list-row"><span class="chat-list-title">'+(i===58?'Bot trực nhật':i===59?'Ads':'Chat '+i)+'</span></button>').join('');
 const rect=e=>{const r=e.getBoundingClientRect();return{x:r.x,y:r.y,w:r.width,h:r.height,b:r.bottom}};
 const measure=()=>({list:rect(list),status:rect(status),footer:rect(footer),position:getComputedStyle(status).position,display:getComputedStyle(status).display,label:rect(label),scrollHeight:list.scrollHeight,clientHeight:list.clientHeight});
 status.hidden=false;list.scrollTop=list.scrollHeight;const visible=measure();
 status.hidden=true;const hidden=measure();
 status.hidden=false;label.textContent='Đang đọc 37/186 phiên · '+('Đây là nhãn tải dài '.repeat(20));const long=measure();
 status.hidden=true;status.hidden=false;label.textContent='Đang đọc 186/186 phiên';const shownAgain=measure();
 return{width:innerWidth,height:innerHeight,visible,hidden,long,shownAgain};})()''')
        visible, hidden = report['visible'], report['hidden']
        assert visible['position'] == 'static', report
        assert visible['list']['h'] > 40 and visible['scrollHeight'] > visible['clientHeight'], report
        assert visible['list']['b'] <= visible['status']['y'] + 1, report
        assert visible['status']['b'] <= visible['footer']['y'] + 1, report
        assert visible['footer']['b'] <= report['height'] + 1, report
        assert hidden['display'] == 'none' and hidden['status']['h'] == 0, report
        assert hidden['list']['h'] >= visible['list']['h'] + visible['status']['h'] - 1, report
        assert hidden['footer'] == visible['footer'], report
        for key in ('long', 'shownAgain'):
            current = report[key]
            assert current['list']['b'] <= current['status']['y'] + 1, report
            assert current['status']['b'] <= current['footer']['y'] + 1, report
            assert current['label']['x'] + current['label']['w'] <= current['status']['x'] + current['status']['w'] + 1, report
            assert current['footer'] == visible['footer'], report
        results.append(report)
    except Exception as error:
        errors.append(repr(error))
    finally:
        window.destroy()

for width, height in [(374, 480), (740, 360), (1024, 720)]:
    window = webview.create_window('Sidebar loading geometry fixture', html=html,
                                   width=width, height=height, hidden=True)
    window.events.loaded += lambda window=window: threading.Thread(target=inspect, args=(window,), daemon=True).start()

with tempfile.TemporaryDirectory(prefix='sidebar-loading-', ignore_cleanup_errors=True) as profile:
    webview.start(gui='edgechromium', private_mode=True, storage_path=profile)
assert not errors, errors
assert len(results) == 3, results
print('PASS actual WebView2 sidebar loading: normal flow above footer, no row overlap, long-label clipping, dynamic show/hide at phone/landscape/desktop sizes')
print(json.dumps(results, indent=2))

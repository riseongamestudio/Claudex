"""Hidden WebView2 geometry check for both shared toolbar surfaces. No UI input."""
import json
from pathlib import Path
import re
import tempfile
import threading
import time
import webview

ROOT=Path(__file__).resolve().parents[1]
APP=ROOT/'app'
html=(APP/'index.html').read_text(encoding='utf-8')
html=re.sub(r'<script\b[^>]*>.*?</script>','',html,flags=re.S)
for path in APP.glob('*.css'):
    html=html.replace(f'<link rel="stylesheet" href="/{path.name}">','<style>'+path.read_text(encoding='utf-8')+'</style>')
window=webview.create_window('Shared toolbar geometry fixture',html=html,width=1280,height=880,hidden=True)
errors=[];results=[]
def run():
    try:
        window.evaluate_js((APP/'view-options.js').read_text(encoding='utf-8'))
        window.evaluate_js((APP/'accounts.js').read_text(encoding='utf-8'))
        window.evaluate_js("""(() => {
          for(const node of document.querySelectorAll('.app-sidebar,.app-header,.shell-footer,#workspace,#stats-workspace,#warnings'))node.hidden=true;
          document.querySelector('.app-shell').style.display='block';
          const accounts=document.querySelector('#accounts-workspace');accounts.hidden=false;accounts.style.padding='20px';
          monitorAccounts.render({now:1800000000,accounts:[]});
          const overview=document.createElement('section');overview.className='overview-toolbar';overview.style.cssText='padding:20px;display:block';accounts.after(overview);
          function field(title,id,values){const label=document.createElement('label');label.append(title);const select=document.createElement('select');select.id=id;for(const text of values){const option=document.createElement('option');option.textContent=text;select.append(option);}label.append(select);return label;}
          window.fixtureOptions=createViewOptions({host:overview,title:'Hiển thị và bộ lọc phiên',view:field('Hiển thị','fixture-view',['Lưới','Danh sách','Chia đôi']),sort:field('Sắp xếp','fixture-sort',['Hoạt động gần nhất','Tên phiên']),density:field('Mật độ','fixture-density',['Vừa','Gọn','Đầy đủ']),filters:[field('Trạng thái','fixture-status',['Tất cả'])]});
        })()""")
        for width in [1280,420,360]:
            window.resize(width,880);time.sleep(.25)
            report=window.evaluate_js("""(() => {
              const mobile=matchMedia('(max-width:760px)').matches;
              return {width:innerWidth,mobile,rows:[...document.querySelectorAll('.view-options')].map(root=>{
                const box=root.getBoundingClientRect(),nodes=[...root.children].filter(node=>getComputedStyle(node).display!=='none');
                return {height:box.height,width:box.width,overflow:root.scrollWidth>root.clientWidth+1,controls:nodes.map(node=>{const field=node.querySelector('select')||node,b=field.getBoundingClientRect(),style=getComputedStyle(field);return {kind:node.classList.contains('view-options-view')?'view':node.classList.contains('view-options-sort')?'sort':node.classList.contains('view-options-density')?'density':node.classList.contains('view-options-filter')?'filter':'count',height:b.height,top:b.top-box.top,font:style.fontSize};})};})};
            })()""")
            assert len(report['rows'])==2,report
            for row in report['rows']:
                assert not row['overflow'],report
                fields=[node for node in row['controls'] if node['kind']!='count']
                expected=36 if report['mobile'] else 34
                assert max(node['top'] for node in fields)-min(node['top'] for node in fields)<1,report
                assert all(abs(node['height']-expected)<1 for node in fields),report
                if report['mobile']:
                    assert [node['kind'] for node in fields]==['view','filter'],report
                    assert abs(row['height']-36)<1,report
            for kind in (['view','filter'] if report['mobile'] else ['view','sort','filter']):
                first=next(node for node in report['rows'][0]['controls'] if node['kind']==kind)
                second=next(node for node in report['rows'][1]['controls'] if node['kind']==kind)
                assert first['font']==second['font'],report
            results.append(report)
        window.evaluate_js('fixtureOptions.open()')
        window.evaluate_js('fixtureOptions.panel.getAnimations().forEach(animation=>animation.finish())')
        modal=window.evaluate_js("""(() => {const node=fixtureOptions.panel,b=node.getBoundingClientRect(),sort=document.querySelector('#fixture-sort'),s=sort.getBoundingClientRect();return {open:node.open,bottom:b.bottom,height:b.height,viewport:innerHeight,density:node.contains(document.querySelector('#fixture-density')),sort:node.contains(sort),sortWidth:s.width,panelWidth:b.width};})()""")
        assert modal['open'] and modal['density'] and modal['sort'] and abs(modal['bottom']-modal['viewport'])<1,modal
        assert modal['sortWidth']>=modal['panelWidth']-45,modal
        window.evaluate_js('fixtureOptions.close()')
    except Exception as error:errors.append(str(error))
    finally:window.destroy()
window.events.loaded+=lambda:threading.Thread(target=run,daemon=True).start()
with tempfile.TemporaryDirectory(prefix='view-options-geometry-',ignore_cleanup_errors=True) as profile:
    webview.start(gui='edgechromium',private_mode=True,storage_path=profile)
assert not errors,errors
assert len(results)==3,results
print('PASS native shared toolbar geometry: same fonts and 34px desktop / 36px single-row mobile at observed client widths '+str([result['width'] for result in results])+'; bottom sheet density and viewport alignment.')
print(json.dumps(results,indent=2))

"""Recorded patches render as changes, including mixed orchestration scripts."""
import json
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / 'app'))
from preview import tool_presentation, patch_details

patch = ('*** Begin Patch\n*** Update File: C:\\repo\\app.py\n@@ function\n'
         ' context\n-old <script>\n+new <script>\n'
         '*** Add File: notes.txt\n+hello\n+\n'
         '*** Delete File: old.txt\n*** End Patch')
script = 'text(await tools.apply_patch(' + json.dumps(patch) + '));\ntext(await tools.exec_command({cmd:"echo separate"}));'
for name, args in [('apply_patch', patch), ('functions.exec', script),
                   ('functions.exec', json.dumps({'code': script})),
                   ('apply_patch', json.dumps({'input': patch}))]:
    sections = tool_presentation(name, args)
    changes = [s for s in sections if s['kind'] == 'diff']
    assert [s['path'] for s in changes] == ['C:\\repo\\app.py', 'notes.txt', 'old.txt']
    assert changes[0]['added'] == changes[0]['removed'] == 1
    assert changes[0]['lines'][2] == {'kind': 'removed', 'text': 'old <script>'}
    assert changes[1]['added'] == 2
    assert changes[2]['lines'] == []  # Never invent deleted content.
    assert patch_details(name, args)['patch_files'] == [s['path'] for s in changes]
assert tool_presentation('functions.exec', script)[-1] == {'kind': 'command', 'text': 'echo separate'}
assert not tool_presentation('functions.exec', 'tools.apply_patch(`*** Begin Patch\n${dynamic}\n*** End Patch`)')
assert tool_presentation('exec_command', {'cmd': 'echo "*** Begin Patch"'}) == [{'kind':'command','text':'echo "*** Begin Patch"'}]
assert not tool_presentation('exec_command', 'echo ordinary')
for fake in ['// tools.apply_patch('+json.dumps(patch)+')',
             '/* tools.apply_patch('+json.dumps(patch)+') */',
             "const s='tools.apply_patch("+json.dumps(patch)+")';",
             'const s=`tools.apply_patch('+json.dumps(patch)+')`;',
             'const regex=/tools.apply_patch("*** Begin Patch")/;',
             json.dumps('tools.apply_patch('+json.dumps(patch)+')'),
             'unrelated.apply_patch('+json.dumps(patch)+')',
             'unrelated.tools.apply_patch('+json.dumps(patch)+')',
             'apply_patch('+json.dumps(patch)+')',
             'tools.apply_patch('+json.dumps(patch)+'+dynamic)']:
    assert not tool_presentation('functions.exec',fake), fake
for fake in ['// tools.exec_command({cmd:"fake"})',
             "const text='tools.exec_command({cmd:\"fake\"})';",
             'other.tools.exec_command({cmd:"fake"})',
             'tools.exec_command({nested:{cmd:"fake"},cmd:variable})',
             'tools.exec_command({cmd:"prefix"+dynamic})',
             'tools.exec_command({cmd:`echo ${privateValue}`})']:
    assert not tool_presentation('functions.exec',fake), fake
assert tool_presentation('functions.exec','const patch="*** Begin Patch"; await tools.exec_command({nested:{cmd:"not actual"},cmd:"echo actual",workdir:"C:/repo"});') == [{'kind':'command','text':'echo actual'}]
assert tool_presentation('functions.exec',"await tools.exec_command({'cmd':'echo first\\necho next'});") == [{'kind':'command','text':'echo first\necho next'}]
assert tool_presentation('functions.exec','await tools.exec_command({cmd:`echo line\necho second`});') == [{'kind':'command','text':'echo line\necho second'}]
assert not tool_presentation('unrelated_tool', {'input':patch,'example':'apply_patch'})
assert not tool_presentation('exec_command', {'cmd':'// tools.apply_patch('+json.dumps(patch)+')'})[0]['kind']=='diff'
print('PASS recorded native/wrapped/mixed patches, per-file +/- context, empty deletion, literal escaping, no dynamic execution')

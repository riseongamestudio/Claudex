# Optional console helper. Packaged separately; it never activates itself.
from pathlib import Path
root = Path(SPECPATH)
a = Analysis([str(root / 'app' / 'desktop_relay.py')], pathex=[str(root / 'app')],
             binaries=[], datas=[(str(root / 'app' / 'relay-protocol-contract.json'), '.'),
                                (str(root / 'app' / 'worker-relay-protocol-contract.json'), '.'),
                                (str(root / 'app' / 'native-thread-controls-protocol-contract.json'), '.')], hiddenimports=[], excludes=[], noarchive=False)
pyz = PYZ(a.pure)
exe = EXE(pyz, a.scripts, a.binaries, a.datas, [], name='CodexDesktopRelay',
          debug=False, strip=False, upx=False, console=True)

param([switch]$SkipSmoke)
$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
Set-Location -LiteralPath $repoRoot
$buildPython = Join-Path $repoRoot '.build-env\Scripts\python.exe'
if (-not (Test-Path -LiteralPath $buildPython)) {
    & py -3.11 -m venv (Join-Path $repoRoot '.build-env')
    if ($LASTEXITCODE -ne 0) { throw 'Python 3.11 x64 is required to build.' }
}
& $buildPython -c "import struct,sys; assert sys.version_info[:2] == (3,11) and struct.calcsize('P') == 8, 'Build requires Python 3.11 x64'"
if ($LASTEXITCODE -ne 0) { throw 'Build environment must use Python 3.11 x64.' }
$dependencyCheck = @'
from pathlib import Path
from importlib.metadata import PackageNotFoundError, version
missing = []
for row in Path('requirements-build.txt').read_text(encoding='utf-8').splitlines():
    row = row.split('#', 1)[0].strip()
    if not row:
        continue
    name, expected = row.split('==', 1)
    try:
        if version(name) != expected:
            missing.append(name)
    except PackageNotFoundError:
        missing.append(name)
raise SystemExit(1 if missing else 0)
'@
& $buildPython -c $dependencyCheck
if ($LASTEXITCODE -ne 0) {
    & $buildPython -m pip install --disable-pip-version-check -r requirements-build.txt
    if ($LASTEXITCODE -ne 0) { throw 'Dependency install failed.' }
}
& $buildPython scripts/collect-notices.py
if ($LASTEXITCODE -ne 0) { throw 'Notice collection failed.' }
& $buildPython -m PyInstaller --noconfirm --clean Cockdex.spec
if ($LASTEXITCODE -ne 0) { throw 'PyInstaller build failed.' }
& $buildPython -m PyInstaller --noconfirm --clean CodexDesktopRelay.spec
if ($LASTEXITCODE -ne 0) { throw 'Desktop relay helper build failed.' }
& $buildPython -m PyInstaller --noconfirm --clean CockdexInput.spec
if ($LASTEXITCODE -ne 0) { throw 'Cockdex human-input helper build failed.' }
& $buildPython -m PyInstaller --noconfirm --clean CockdexWorker.spec
if ($LASTEXITCODE -ne 0) { throw 'Cockdex worker CLI build failed.' }
$outputFolder = Join-Path $repoRoot 'dist\Cockdex'
Copy-Item -LiteralPath (Join-Path $repoRoot 'dist\CockdexInput.exe') -Destination $outputFolder -Force
Copy-Item -LiteralPath (Join-Path $repoRoot 'dist\CockdexWorker.exe') -Destination $outputFolder -Force
& $buildPython scripts/worker-package-manifest.py (Join-Path $outputFolder 'CockdexWorker.exe') --output (Join-Path $outputFolder 'worker-package-manifest.json')
if ($LASTEXITCODE -ne 0) { throw 'Worker package manifest failed.' }
$relayFolder = Join-Path $outputFolder 'desktop-relay'
New-Item -ItemType Directory -Path $relayFolder -Force | Out-Null
Copy-Item -LiteralPath (Join-Path $repoRoot 'dist\CodexDesktopRelay.exe') -Destination $relayFolder -Force
Copy-Item -LiteralPath (Join-Path $repoRoot 'scripts\disable-desktop-relay.ps1') -Destination $relayFolder -Force
Copy-Item -LiteralPath (Join-Path $repoRoot 'README.md') -Destination $outputFolder
Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'desktop-permission-hook.ps1') -Destination $outputFolder
if (Test-Path -LiteralPath (Join-Path $repoRoot 'docs')) {
    Copy-Item -LiteralPath (Join-Path $repoRoot 'docs') -Destination $outputFolder -Recurse -Force
}
$bridgeSource = Join-Path $repoRoot 'integrations\bridge-claude-codex'
if (-not (Test-Path -LiteralPath (Join-Path $bridgeSource 'scripts\install.mjs'))) {
    throw 'Vendored bridge installer is missing; do not ship a partial Windows package.'
}
$integrationFolder = Join-Path $outputFolder 'integrations'
New-Item -ItemType Directory -Path $integrationFolder -Force | Out-Null
Copy-Item -LiteralPath $bridgeSource -Destination $integrationFolder -Recurse -Force
if (Test-Path -LiteralPath (Join-Path $repoRoot 'LICENSE')) {
    Copy-Item -LiteralPath (Join-Path $repoRoot 'LICENSE') -Destination $outputFolder
}
if (Test-Path -LiteralPath (Join-Path $repoRoot 'Enable-Phone.ps1')) {
    Copy-Item -LiteralPath (Join-Path $repoRoot 'Enable-Phone.ps1') -Destination $outputFolder
    Copy-Item -LiteralPath (Join-Path $repoRoot 'Enable-Phone.cmd') -Destination $outputFolder
}
if (-not $SkipSmoke) {
    & $buildPython scripts/smoke-worker-frozen.py (Join-Path $outputFolder 'CockdexWorker.exe')
    if ($LASTEXITCODE -ne 0) { throw 'Frozen worker offline smoke test failed.' }
    & $buildPython scripts/smoke-frozen.py (Join-Path $outputFolder 'Cockdex.exe')
    if ($LASTEXITCODE -ne 0) { throw 'Frozen backend smoke test failed.' }
    & $buildPython scripts/smoke-discovery.py (Join-Path $outputFolder 'Cockdex.exe')
    if ($LASTEXITCODE -ne 0) { throw 'Frozen LAN discovery smoke test failed.' }
    & $buildPython scripts/smoke-gui.py (Join-Path $outputFolder 'Cockdex.exe')
    if ($LASTEXITCODE -ne 0) { throw 'Frozen native WebView2 smoke test failed.' }
}
$archive = Join-Path $repoRoot 'dist\Cockdex-windows-x64.zip'
Compress-Archive -LiteralPath $outputFolder -DestinationPath $archive -Force
$file = Get-Item -LiteralPath $archive
Write-Host ('Portable archive: {0} ({1:N1} MiB)' -f $file.FullName, ($file.Length / 1MB))
Get-FileHash -LiteralPath $archive -Algorithm SHA256

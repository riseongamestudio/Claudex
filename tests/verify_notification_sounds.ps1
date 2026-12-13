$ErrorActionPreference = 'Stop'
# Construct native Windows toast objects without showing them on a muted desktop.
$source = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot '../app/toast.ps1')
$show = '[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)'
if (!$source.Contains($show)) { throw 'Unexpected toast renderer' }
$render = [scriptblock]::Create($source.Replace($show, 'return $toast.Content.GetXml()'))
$expected = @{questions='Notification.IM'; completions='Notification.Mail'; pairing=''}
foreach ($category in $expected.Keys) {
    $data = @{action='show';category=$category;tag='fixture';title='QA';body='Sample';url='cockdex://request?fixture=1'}
    $payload = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes(($data | ConvertTo-Json)))
    [xml]$doc = & $render -Payload $payload
    $nodes = $doc.SelectNodes('/toast/audio')
    if ($nodes.Count -ne 1) { throw 'Expected one audio directive' }
    if ($category -eq 'pairing') {
        if ($nodes[0].GetAttribute('silent') -ne 'true') { throw 'Unexpected pairing sound' }
    } elseif ($nodes[0].GetAttribute('src') -ne "ms-winsoundevent:$($expected[$category])") {
        throw "Wrong audio for $category"
    }
    Write-Output "PASS $category $($nodes[0].OuterXml)"
}

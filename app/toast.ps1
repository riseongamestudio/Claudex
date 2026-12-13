param([Parameter(Mandatory=$true)][string]$Payload)
$ErrorActionPreference = 'Stop'
$notice = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($Payload)) | ConvertFrom-Json
$appId = 'com.riseon.cockdex'
[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType=WindowsRuntime] > $null
if ($notice.action -eq 'remove') {
    [Windows.UI.Notifications.ToastNotificationManager]::History.Remove([string]$notice.tag, 'monitor', $appId)
    exit 0
}
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType=WindowsRuntime] > $null
$escape = { param($value) [Security.SecurityElement]::Escape([string]$value) }
$launch = & $escape $notice.url
$title = & $escape $notice.title
$body = & $escape $notice.body
$actions = ''
foreach ($item in @($notice.actions) | Select-Object -First 3) {
    if ($null -eq $item -or [string]::IsNullOrWhiteSpace([string]$item.label)) { continue }
    $target = [string]$item.url
    if (-not ($target.StartsWith('cockdex://respond?token=') -or $target.StartsWith('cockdex://request?'))) { continue }
    $label = & $escape $item.label
    $argument = & $escape $target
    $actions += "<action content=`"$label`" arguments=`"$argument`" activationType=`"protocol`"/>"
}
if ($actions) { $actions = "<actions>$actions</actions>" }
$audio = switch ($notice.category) {
    'questions' { '<audio src="ms-winsoundevent:Notification.IM"/>' }
    'completions' { '<audio src="ms-winsoundevent:Notification.Mail"/>' }
    default { '<audio silent="true"/>' }
}
$xml = New-Object Windows.Data.Xml.Dom.XmlDocument
$xml.LoadXml("<toast activationType=`"protocol`" launch=`"$launch`"><visual><binding template=`"ToastGeneric`"><text>$title</text><text>$body</text></binding></visual>$actions$audio</toast>")
$toast = [Windows.UI.Notifications.ToastNotification]::new($xml)
$toast.Tag = [string]$notice.tag
$toast.Group = 'monitor'
[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)

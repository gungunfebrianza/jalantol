# Optional current-user integration. Run with -Startup and/or -Explorer.
[CmdletBinding()]
param(
  [Parameter(Mandatory)][string]$Binary,
  [Parameter(Mandatory)][string]$Source,
  [string]$Restore,
  [ValidatePattern('^[a-zA-Z0-9_-]+$')][string]$Device='windows',
  [ValidateRange(1,65535)][int]$Port=7440,
  [switch]$Startup,[switch]$Explorer,[switch]$Encrypt,[switch]$Uninstall
)
$ErrorActionPreference='Stop'
$exe=(Resolve-Path -LiteralPath $Binary).Path
$root=(Resolve-Path -LiteralPath $Source).Path
$link=Join-Path ([Environment]::GetFolderPath('Startup')) 'Jalantol Drive.lnk'
$key='HKCU:\Software\Classes\Directory\shell\JalantolDrive'
if (-not ($Startup -or $Explorer)) { throw 'Choose -Startup or -Explorer' }
if ($Uninstall) {
  if ($Startup -and (Test-Path -LiteralPath $link)) { Remove-Item -LiteralPath $link }
  if ($Explorer -and (Test-Path -LiteralPath $key)) {
    Remove-Item -LiteralPath "$key\command"
    Remove-Item -LiteralPath $key
  }
  return
}
function Format-JalantolArgument([string]$Path) {
  if ($Path.Contains('"')) { throw 'Unsupported path' }
  return '"' + ($Path -replace '(\\+)$','$1$1') + '"'
}
$quoted=Format-JalantolArgument $root
if ($Startup) {
  if (!$Restore) {throw 'Choose an existing restore directory with -Restore'}
  $dest=Format-JalantolArgument (Resolve-Path -LiteralPath $Restore).Path
  $entry=(New-Object -ComObject WScript.Shell).CreateShortcut($link)
  $entry.TargetPath=$exe
  $entry.Arguments="drive run $quoted --device $Device --restore-dir $dest --port $Port --tray"
  if ($Encrypt) { $entry.Arguments+=' --encrypt' }
  $entry.WindowStyle=7
  $entry.Save()
}
if ($Explorer) {
  New-Item -Path "$key\command" -Force | Out-Null
  Set-Item -LiteralPath $key -Value 'Preview in Jalantol Drive'
  Set-Item -LiteralPath "$key\command" -Value ('"'+$exe+'" drive select '+$quoted+' "%1" --port '+$Port)
}

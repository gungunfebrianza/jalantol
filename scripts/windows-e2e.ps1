# End to end on Windows: `jalantol service install` registers a Task Scheduler
# task that starts the share at sign-in with a fixed key; then status, a
# reinstall that keeps the key, and an uninstall that stops the share. CI runs
# it on Windows runners. It adds and then removes the task "Jalantol\Share e2e"
# and its key file in the current account, and shares a temporary folder on
# 127.0.0.1:7534.
#
#     pwsh scripts/windows-e2e.ps1 target\release\jalantol.exe
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Binary)
$ErrorActionPreference = 'Stop'
$exe = (Resolve-Path -LiteralPath $Binary).Path
$task = 'Jalantol\Share e2e'
$work = Join-Path ([IO.Path]::GetTempPath()) ("jalantol-e2e-" + [guid]::NewGuid())
$share = Join-Path $work 'always'
New-Item -ItemType Directory -Path $share | Out-Null
Set-Content -LiteralPath (Join-Path $share 'steady.txt') -Value 'steady'

function Jalantol {
  $out = & $exe @args
  if ($LASTEXITCODE) { throw "jalantol $args exited with $LASTEXITCODE" }
  $out
}
# True once `jalantol ls` gets the shared file with the key in JALANTOL_TOKEN.
function Answers {
  $list = & $exe ls 127.0.0.1:7534 2>$null
  ($LASTEXITCODE -eq 0) -and (($list | Out-String) -match 'steady\.txt')
}

try {
  Write-Host '== service install: a Task Scheduler share with a fixed key'
  $installed = Jalantol service install $share --name e2e --bind 127.0.0.1 --port 7534
  $installed | Write-Host
  $match = $installed | Select-String -Pattern '^Access key: (.+)$'
  if (-not $match) { throw 'service install printed no access key' }
  $key = $match.Matches[0].Groups[1].Value.Trim()
  $env:JALANTOL_TOKEN = $key
  $up = $false
  for ($i = 0; $i -lt 60 -and -not $up; $i++) {
    if (Answers) { $up = $true } else { Start-Sleep -Seconds 1 }
  }
  if (-not $up) {
    schtasks /Query /TN $task /V /FO LIST | Write-Host
    throw 'the share the task started did not answer'
  }

  $status = (Jalantol service status --name e2e) | Out-String
  Write-Host $status
  if ($status -notmatch 'State: Running') { throw 'service status does not say Running' }
  if ($status -notmatch 'Listening: yes \(http://127\.0\.0\.1:7534/\)') { throw 'service status does not confirm Listening: yes' }
  $listed = (Jalantol service list --json) | ConvertFrom-Json
  $entry = @($listed) | Where-Object { $_.name -eq 'e2e' } | Select-Object -First 1
  if (-not $entry -or $entry.port -ne 7534 -or -not $entry.listening) { throw 'service list --json did not report listening e2e service' }
  # The key lives in a private file, never in the task.
  $xml = (schtasks /Query /TN $task /XML) | Out-String
  if ($xml.Contains($key)) { throw 'the access key is in the task' }

  Write-Host '== install again: the key stays'
  $again = (Jalantol service install $share --name e2e --bind 127.0.0.1 --port 7534) | Out-String
  if ($again -notmatch 'Access key unchanged') { throw 'a second install changed the key' }
  $up = $false
  for ($i = 0; $i -lt 60 -and -not $up; $i++) {
    if (Answers) { $up = $true } else { Start-Sleep -Seconds 1 }
  }
  if (-not $up) { throw 'the share did not come back after a second install' }

  Write-Host '== uninstall: the task goes and the share stops'
  $removed = (Jalantol service uninstall --name e2e) | Out-String
  if ($removed -notmatch 'Removed Jalantol\\Share e2e') { throw 'service uninstall did not say it removed the task' }
  schtasks /Query /TN $task 2>$null | Out-Null
  if ($LASTEXITCODE -eq 0) { throw 'the task is still in Task Scheduler' }
  $down = $false
  for ($i = 0; $i -lt 20 -and -not $down; $i++) {
    if (Answers) { Start-Sleep -Seconds 1 } else { $down = $true }
  }
  if (-not $down) { throw 'the share still answers after uninstall' }
  $after = @((Jalantol service list --json) | ConvertFrom-Json) | Where-Object { $_.name -eq 'e2e' }
  if ($after) { throw 'service list --json still contains e2e after uninstall' }
  Write-Host 'Windows end-to-end check passed'
}
finally {
  # In case a check failed before the uninstall; with nothing left to
  # remove it exits 1, which must not become the script's result. A failed
  # check still fails the script: it threw.
  & $exe service uninstall --name e2e 2>$null | Out-Null
  $global:LASTEXITCODE = 0
  Remove-Item Env:JALANTOL_TOKEN -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}

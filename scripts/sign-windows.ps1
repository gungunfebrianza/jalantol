param([Parameter(Mandatory)][string]$CertificateThumbprint,
      [Parameter(Mandatory)][string]$TimestampUrl,
      [string]$Binary='target\release\jalantol.exe')
$ErrorActionPreference='Stop'
if ($TimestampUrl -notmatch '^https://') { throw 'Provide an HTTPS timestamp authority' }
$cert = Get-Item -LiteralPath "Cert:\CurrentUser\My\$CertificateThumbprint"
$result = Set-AuthenticodeSignature -LiteralPath $Binary -Certificate $cert -HashAlgorithm SHA256 -TimestampServer $TimestampUrl
if ($result.Status -ne 'Valid') { throw $result.StatusMessage }
Get-AuthenticodeSignature -LiteralPath $Binary

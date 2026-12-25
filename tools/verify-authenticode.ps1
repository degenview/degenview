# Fails unless every file carries a valid, timestamped Authenticode signature made with the
# certificate whose serial number is in CERTUM_CERT_SERIAL.
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Files)

$ErrorActionPreference = 'Stop'
if (-not $env:CERTUM_CERT_SERIAL) { throw 'CERTUM_CERT_SERIAL is not set' }
$want = ($env:CERTUM_CERT_SERIAL -replace '[:\s]', '').TrimStart('0')

foreach ($file in $Files) {
  $signature = Get-AuthenticodeSignature -LiteralPath $file
  if ($signature.Status -ne 'Valid') { throw "${file}: $($signature.Status): $($signature.StatusMessage)" }
  $serial = $signature.SignerCertificate.SerialNumber.TrimStart('0')
  if ($serial -ne $want) { throw "${file}: signed with certificate $serial, expected $want" }
  # Without a timestamp the signature dies with the certificate.
  if (-not $signature.TimeStamperCertificate) { throw "${file}: no timestamp" }
  Write-Host "${file}: signed by $($signature.SignerCertificate.Subject)"
}

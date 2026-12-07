# Authenticode-signs files with Azure Artifact Signing, then checks each signature.
#
#   tools/windows-sign.ps1 <file>...
#
# Needs an Azure CLI login and the variables tools/windows-sign-setup.ps1 sets. Inno Setup runs this
# too, for the uninstaller and the installer (tools/windows-installer.sh).
param([Parameter(Mandatory, ValueFromRemainingArguments)][string[]]$Files)
$ErrorActionPreference = 'Stop'

foreach ($name in 'WINDOWS_SIGNTOOL', 'WINDOWS_SIGN_DLIB', 'WINDOWS_SIGN_METADATA') {
  if (-not [Environment]::GetEnvironmentVariable($name)) { throw "$name is not set" }
}

# The signing certificate lives three days; the timestamp is what keeps a signature valid after it.
& $env:WINDOWS_SIGNTOOL sign /v /fd SHA256 /tr 'http://timestamp.acs.microsoft.com' /td SHA256 `
  /dlib $env:WINDOWS_SIGN_DLIB /dmdf $env:WINDOWS_SIGN_METADATA @Files
if ($LASTEXITCODE -ne 0) { throw "signtool sign failed with exit code $LASTEXITCODE" }

# /tw makes a missing timestamp a failure (exit code 2).
& $env:WINDOWS_SIGNTOOL verify /pa /tw @Files
if ($LASTEXITCODE -ne 0) { throw "signtool verify failed with exit code $LASTEXITCODE" }

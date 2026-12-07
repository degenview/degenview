# Gets a Windows runner ready to sign with Azure Artifact Signing: fetches Microsoft's signing client
# (pinned by hash), finds signtool and writes the metadata file tools/windows-sign.ps1 signs with.
# Run it before the job logs in to Azure, so nothing is downloaded while the job can sign.
#
# Reads AZURE_SIGNING_ENDPOINT, AZURE_SIGNING_ACCOUNT and AZURE_SIGNING_PROFILE, and writes
# WINDOWS_SIGNTOOL, WINDOWS_SIGN_DLIB and WINDOWS_SIGN_METADATA to $GITHUB_ENV.
$ErrorActionPreference = 'Stop'

# Microsoft.ArtifactSigning.Client from nuget.org; the hash is the one nuget.org's catalog lists.
# To bump it, take both from there, no sooner than a week after the version was published.
$version = '1.0.151'
$sha512 = 'BvPApD/Bxbzj2uf8qBYJ0wPoZYvAySHfrsIMZ2JkMQXy7NdTbQ81Gs71A0n/tOYOIWk3xpKY3YVZ1VtH0jcZhQ=='

foreach ($name in 'AZURE_SIGNING_ENDPOINT', 'AZURE_SIGNING_ACCOUNT', 'AZURE_SIGNING_PROFILE') {
  if (-not [Environment]::GetEnvironmentVariable($name)) {
    throw "$name is not set. It is a variable of the release environment."
  }
}

$dir = Join-Path $env:RUNNER_TEMP 'artifact-signing'
New-Item -Force -ItemType Directory $dir | Out-Null
$package = Join-Path $dir 'client.zip'
$name = 'microsoft.artifactsigning.client'
Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$name/$version/$name.$version.nupkg" -OutFile $package
$actual = [Convert]::ToBase64String([Security.Cryptography.SHA512]::HashData([IO.File]::ReadAllBytes($package)))
if ($actual -cne $sha512) { throw "the signing client's SHA-512 is $actual, not the pinned one" }
Expand-Archive -Force -LiteralPath $package -DestinationPath (Join-Path $dir 'client')

$dlib = Join-Path $dir 'client\bin\x64\Azure.CodeSigning.Dlib.dll'
if (-not (Test-Path -LiteralPath $dlib)) { throw "the signing client holds no $dlib" }

# The newest Windows SDK's x64 signtool; the client library next to it is x64 too.
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" |
  Sort-Object { [version]$_.Directory.Parent.Name } |
  Select-Object -Last 1
if (-not $signtool) { throw 'no signtool.exe in the Windows SDK' }

# Only the Azure CLI's login (azure/login) may sign; every other way of finding a credential is off.
$metadata = Join-Path $dir 'metadata.json'
@{
  Endpoint               = $env:AZURE_SIGNING_ENDPOINT
  CodeSigningAccountName = $env:AZURE_SIGNING_ACCOUNT
  CertificateProfileName = $env:AZURE_SIGNING_PROFILE
  ExcludeCredentials     = @(
    'EnvironmentCredential', 'WorkloadIdentityCredential', 'ManagedIdentityCredential',
    'SharedTokenCacheCredential', 'VisualStudioCredential', 'VisualStudioCodeCredential',
    'AzurePowerShellCredential', 'AzureDeveloperCliCredential', 'InteractiveBrowserCredential')
} | ConvertTo-Json | Set-Content -LiteralPath $metadata

@(
  "WINDOWS_SIGNTOOL=$($signtool.FullName)"
  "WINDOWS_SIGN_DLIB=$dlib"
  "WINDOWS_SIGN_METADATA=$metadata"
) | Add-Content -LiteralPath $env:GITHUB_ENV
Write-Host "Signing client $version and $($signtool.FullName) are ready"

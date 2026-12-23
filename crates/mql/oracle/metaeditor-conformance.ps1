param(
    [string]$Root = 'C:\dv\mql\conformance'
)

$ErrorActionPreference = 'Stop'
$exe = 'C:\Program Files\MetaTrader 5\MetaEditor64.exe'
$logDir = Join-Path $Root 'logs'
New-Item -ItemType Directory -Force -Path $logDir | Out-Null

$results = @()
foreach ($dir in @('valid', 'invalid', 'semantic_valid', 'semantic_invalid')) {
    $folder = Join-Path $Root $dir
    if (-not (Test-Path $folder)) { continue }
    $files = Get-ChildItem -Path $folder -Filter *.mq5 | Sort-Object Name
    foreach ($file in $files) {
        $rel = "$dir/$($file.Name)"
        $log = Join-Path $logDir ($dir + '_' + $file.BaseName + '.log')
        if (Test-Path $log) { Remove-Item -Force $log }
        $argLine = '/compile:"' + $file.FullName + '" /log:"' + $log + '"'
        $process = Start-Process -FilePath $exe -ArgumentList $argLine -Wait -PassThru -WindowStyle Hidden
        $results += [pscustomobject]@{
            path = $rel
            exit = $process.ExitCode
            log_exists = (Test-Path $log)
            log = $log
        }
    }
}

$summary = [pscustomobject]@{
    metaeditor = (Get-Item $exe).VersionInfo.ProductVersion
    files = $results
}
$summary | ConvertTo-Json -Depth 5 | Set-Content -Encoding UTF8 (Join-Path $Root 'run.json')

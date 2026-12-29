param([switch]$NoBrowser, [int]$Port = 5173)
$ErrorActionPreference = 'Stop'
$projectRoot = $PSScriptRoot
$url = "http://127.0.0.1:$Port"

function Test-CueServer {
    try {
        $response = Invoke-RestMethod -Uri "$url/api/network" -TimeoutSec 2
        return $response.server -eq 'cue-local-v3'
    } catch { return $false }
}

Push-Location -LiteralPath $projectRoot
try {
    if (-not (Get-Command node.exe -ErrorAction SilentlyContinue)) {
        throw 'Node.js is required. Install Node.js 22 LTS or newer, then open Cue again.'
    }
    if (-not (Test-Path -LiteralPath (Join-Path $projectRoot 'node_modules\vite\bin\vite.js'))) {
        Write-Host 'Setting up Cue for the first time...'
        & npm.cmd ci
        if ($LASTEXITCODE -ne 0) { throw 'Setup did not complete. Check your internet connection and try again.' }
    }
    $buildEntry = Join-Path $projectRoot 'dist\index.html'
    $sourceFiles = @(Get-ChildItem -LiteralPath (Join-Path $projectRoot 'src'), (Join-Path $projectRoot 'public') -File -Recurse)
    $sourceFiles += Get-Item -LiteralPath (Join-Path $projectRoot 'index.html'), (Join-Path $projectRoot 'package-lock.json')
    $newestSource = $sourceFiles | Sort-Object LastWriteTimeUtc -Descending | Select-Object -First 1
    if (-not (Test-Path -LiteralPath $buildEntry) -or $newestSource.LastWriteTimeUtc -gt (Get-Item -LiteralPath $buildEntry -ErrorAction SilentlyContinue).LastWriteTimeUtc) {
        Write-Host 'Preparing your studio...'
        & npm.cmd run build
        if ($LASTEXITCODE -ne 0) { throw 'Cue could not build. See the message above for details.' }
    }
    if (-not (Test-CueServer)) {
        $nodePath = (Get-Command node.exe).Source
        $installedNode = Join-Path $env:ProgramFiles 'nodejs\node.exe'
        if (Test-Path -LiteralPath $installedNode) { $nodePath = $installedNode }
        $serverPath = Join-Path $projectRoot 'server\index.mjs'
        $serverArgs = @(('"{0}"' -f $serverPath), '--port', "$Port")
        $server = Start-Process -FilePath $nodePath -ArgumentList $serverArgs -WorkingDirectory $projectRoot -WindowStyle Hidden -PassThru -RedirectStandardOutput (Join-Path $projectRoot ".cue-output-$Port.log") -RedirectStandardError (Join-Path $projectRoot ".cue-error-$Port.log")
        @{ pid = $server.Id; started = $server.StartTime.ToUniversalTime().ToString('o'); url = $url; project = $projectRoot; status = 'running' } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $projectRoot ".cue-server-$Port.json") -Encoding UTF8
        for ($attempt = 0; $attempt -lt 25; $attempt++) {
            if (Test-CueServer) { break }
            $server.Refresh()
            if ($server.HasExited) { throw "Cue could not start. Port $Port may already be in use. See .cue-error-$Port.log in this folder." }
            Start-Sleep -Milliseconds 300
        }
        if (-not (Test-CueServer)) { throw "Cue took too long to start. Open .cue-error-$Port.log in this folder for details." }
    }
    Write-Host "Cue is ready at $url"
    $network = Invoke-RestMethod -Uri "$url/api/network" -TimeoutSec 3
    foreach ($address in $network.urls) { Write-Host "On your phone or tablet: $address" }
    foreach ($address in $network.secureUrls) { Write-Host "For phone voice: $address (trust the Cue certificate first; see $url/voice-setup)" }
    if (-not $NoBrowser) { Start-Process $url }
} finally { Pop-Location }

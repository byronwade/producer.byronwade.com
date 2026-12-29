$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $root
try {
    if (-not (Test-Path -LiteralPath '.voice-runtime\Scripts\python.exe')) { & python -m venv .voice-runtime }
    if ($LASTEXITCODE -ne 0) { throw 'Could not prepare the local speech runtime.' }
    & .\.voice-runtime\Scripts\python.exe -m pip install --disable-pip-version-check -r server\voice-requirements.txt
    if ($LASTEXITCODE -ne 0) { throw 'Could not install local speech recognition.' }
    & .\.voice-runtime\Scripts\python.exe scripts\setup-local-voice.py
    if ($LASTEXITCODE -ne 0) { throw 'Could not download the speech model.' }
} finally { Pop-Location }

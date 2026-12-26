# Speaks each line of a text file with one of Windows' offline voices, one WAV per line.
param([string]$Text, [string]$Voice, [string]$Out)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.SpeechSynthesis.SpeechSynthesizer, Windows.Media.SpeechSynthesis, ContentType = WindowsRuntime]
$null = [Windows.Media.SpeechSynthesis.SpeechSynthesisStream, Windows.Media.SpeechSynthesis, ContentType = WindowsRuntime]
$found = [Windows.Media.SpeechSynthesis.SpeechSynthesizer]::AllVoices | Where-Object DisplayName -eq $Voice
if (-not $found) { throw "This Windows has no voice called $Voice" }
$speaker = New-Object Windows.Media.SpeechSynthesis.SpeechSynthesizer
$speaker.Voice = $found
$wait = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
  $_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
} | Select-Object -First 1
$wait = $wait.MakeGenericMethod([Windows.Media.SpeechSynthesis.SpeechSynthesisStream])
$i = 0
foreach ($line in Get-Content -LiteralPath $Text -Encoding UTF8) {
  $sound = [System.IO.WindowsRuntimeStreamExtensions]::AsStreamForRead($wait.Invoke($null, @($speaker.SynthesizeTextToStreamAsync($line))).Result)
  $file = [IO.File]::Create("$Out-$i.wav")
  $sound.CopyTo($file)
  $file.Close()
  $i++
}

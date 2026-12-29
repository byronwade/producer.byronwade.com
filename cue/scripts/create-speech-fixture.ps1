$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Speech
$root = Split-Path -Parent $PSScriptRoot
$path = Join-Path $root 'temp\voice-fixture.wav'
Add-Type -ReferencedAssemblies ([System.Speech.Synthesis.SpeechSynthesizer].Assembly.Location) -TypeDefinition @'
using System.Collections.Generic;
using System.Speech.Synthesis;
using System.Speech.AudioFormat;
public class CueFixtureWord {
    public string text;
    public double time;
}
public static class CueFixture {
    public static List<CueFixtureWord> Create(string path) {
        var words = new List<CueFixtureWord>();
        using (var voice = new SpeechSynthesizer()) {
            voice.SetOutputToWaveFile(path, new SpeechAudioFormatInfo(16000, AudioBitsPerSample.Sixteen, AudioChannel.Mono));
            voice.SpeakProgress += (sender, args) => words.Add(new CueFixtureWord { text = args.Text, time = args.AudioPosition.TotalMilliseconds });
            voice.SpeakSsml("<speak version=\"1.0\" xmlns=\"http://www.w3.org/2001/10/synthesis\" xml:lang=\"en-US\"><break time=\"1000ms\"/>Every great idea starts with a little courage.<break time=\"3000ms\"/>You do not need all the answers. You just need to begin.<break time=\"1000ms\"/></speak>");
        }
        return words;
    }
}
'@
[CueFixture]::Create($path) | ConvertTo-Json | Set-Content -LiteralPath "$path.json" -Encoding UTF8
Get-Item -LiteralPath $path | Select-Object Name,Length

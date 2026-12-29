import json
import sys
from vosk import Model, KaldiRecognizer, SetLogLevel

SetLogLevel(-1)
model = Model(sys.argv[1])
recognizer = KaldiRecognizer(model, 16000)
print(json.dumps({'type': 'ready'}), flush=True)
previous = ''
while True:
    # One 80 ms PCM packet. A larger blocking read adds latency at every update.
    audio = sys.stdin.buffer.read(2560)
    if not audio:
        break
    final = recognizer.AcceptWaveform(audio)
    result = json.loads(recognizer.Result() if final else recognizer.PartialResult())
    text = result.get('text' if final else 'partial', '')
    if text and (final or text != previous):
        print(json.dumps({'type': 'final' if final else 'partial', 'text': text}), flush=True)
    previous = '' if final else text
result = json.loads(recognizer.FinalResult()).get('text', '')
if result:
    print(json.dumps({'type': 'final', 'text': result}), flush=True)

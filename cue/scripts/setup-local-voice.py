from pathlib import Path
from urllib.request import urlretrieve
from zipfile import ZipFile

root = Path(__file__).resolve().parents[1]
models = root / '.voice-models'
models.mkdir(exist_ok=True)
target = models / 'vosk-model-small-en-us-0.15'
if all((target / name).exists() for name in ['conf/model.conf', 'am/final.mdl', 'graph/HCLr.fst', 'graph/Gr.fst']):
    print('Local speech model is ready.')
else:
    archive = models / 'english.zip'
    print('Downloading the local English speech model...', flush=True)
    urlretrieve('https://alphacephei.com/vosk/models/vosk-model-small-en-us-0.15.zip', archive)
    with ZipFile(archive) as bundle:
        for entry in bundle.infolist():
            destination = (models / entry.filename).resolve()
            if not destination.is_relative_to(models.resolve()):
                raise RuntimeError('Invalid model archive path')
        if bundle.testzip() is not None:
            raise RuntimeError('Speech model archive failed its integrity check')
        bundle.extractall(models)
    archive.unlink()
    print('Local speech model is ready.', flush=True)

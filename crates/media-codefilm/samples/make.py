"""Fill in where the sample pictures are: python make.py 16:9 > request.json, then
media-codefilm codefilm_render NEW_FOLDER < request.json
"Tern", its places and its numbers are invented for this sample."""
import json, pathlib, sys

here = pathlib.Path(__file__).resolve().parent
film = json.loads((here / "tern.json").read_text(encoding="utf-8"))
film["format"] = sys.argv[1] if len(sys.argv) > 1 else "16:9"
for shot in film["shots"]:
    if film["format"] == "9:16" and shot["id"] == "tern":
        shot["camera"] = {"move": "push", "amount": 0.3}  # The words sit under the product here, so it grows less.
    for name in ("picture", "cutout"):
        if shot["settings"].get(name):
            shot["settings"][name] = str(here / shot["settings"][name])
print(json.dumps({"film": film}))

# Building the portable Windows app

These steps make the same package from the same commit, in any folder. Each step writes only to a new folder or file. Nothing is downloaded, and nothing you already have is replaced.

## What you need

| Tool | Used for |
| --- | --- |
| Rust 1.91.1 for `x86_64-pc-windows-msvc` | Building the two programs |
| Visual Studio Build Tools with the Windows SDK | Linking |
| LLVM with `clang` on the path | Reading the OBS headers |
| Python 3.12 or later, and Git | Running these scripts |
| The Preview 2 package, unpacked | The OBS files are copied from it. They must be the reviewed ones |
| `python-3.14.11-embed-amd64.zip` from python.org | The Python that Studio ships. Its hash is checked |
| FFmpeg 9.1 full build from gyan.dev | The FFmpeg that Studio ships. Its hash is checked |

The crates in `Cargo.lock` must already be in Cargo's folder. If the build says one is missing, run `cargo fetch --locked` while online, then start again.

## Build it

Use an empty work folder. It is called `WORK` here. Until the app branch is merged, the commit to build is `app/connect-tools`. A commit that cannot be packaged is refused at the first step.

```
python scripts/build_manifest.py export   --repo . --commit app/connect-tools --dest WORK/a
python scripts/build_manifest.py build    --source WORK/a/source --target WORK/a/target
python scripts/build_manifest.py package  --source WORK/a/source --target WORK/a/target --base PREVIEW_2 --python-zip PYTHON_ZIP --ffmpeg FFMPEG/bin --dest WORK/a/app --zip WORK/a/zip
python scripts/build_manifest.py manifest --source WORK/a/source --target WORK/a/target --package WORK/a/app --base PREVIEW_2 --python-zip PYTHON_ZIP --out WORK/a/manifest.json
```

- **Export** holds only committed files, always with the same line endings, and records one hash for all of them. Every later step stops if a file in the source was changed, added or removed.
- **Build** passes on only the few Windows settings the tools need. Your own compiler flags do not reach it. It stops if there is a Cargo settings file in Cargo's folder or in a folder above the source, because Cargo would read it. It keeps your folders and the time of the build out of the programs. It also makes a Tauri release build. A plain `cargo build --release` makes a Tauri development build, which holds your source folder.
- **Package** and **manifest** compare every file with the place it came from: the build, the exported source, the Python ZIP, FFmpeg and the reviewed OBS files. A stray, changed or missing file stops the step. The hashes are near the top of the package step in `scripts/build_manifest.py`. Change one only after reviewing the new files.

Set `CARGO_BUILD_JOBS` to use more processor cores. The default is 2.

## Check it

Do the four steps again in a second folder, `WORK/b`. Then run these:

```
python scripts/verify_build.py compare   --a WORK/a/app --b WORK/b/app
python scripts/verify_build.py files     --package WORK/a/app --manifest WORK/a/manifest.json
python scripts/verify_build.py scan      --package WORK/a/app --source WORK/a/source
python scripts/verify_build.py libraries --package WORK/a/app
python scripts/verify_build.py run       --package WORK/a/app --scratch WORK/run --window --hide WORK/a/source --hide WORK/a/target
python scripts/verify_dependencies.py advisories --source WORK/a/source --deny
python scripts/verify_dependencies.py notices    --manifest WORK/a/manifest.json --package WORK/a/app --draft WORK/notices.md
python scripts/verify_dependencies.py tools      --package WORK/a/app --try
```

Each command ends with 0 when its check passes and 1 when it does not.

- `files` also shows when a manifest was edited. That catches a mistake. It is not a signature, so it cannot stop someone who means to deceive.
- `scan` looks for your account name, computer name, Git name and email. Any of these fails the check, in any file or file name. It also looks for folders, network addresses, email addresses and keys. It knows a key by its usual start, such as `sk-`, `ghp_` or `AKIA`, so it cannot see a key of another kind. It finds a key inside a program too, where the text before it can touch it. A plain `sk-` key that touches the text before it must have 32 or more characters after `sk-`, with a capital, a small letter and a digit. A shorter or simpler one is missed there. A lowercase key with hyphens after its start, such as `sk-or-v1-`, is missed everywhere. Folders, network addresses, email addresses and keys fail the check in Studio's own files and in unknown files, and are only listed in known files from other projects. Add other private words with `--word`. A name shorter than four letters cannot be searched for, and the check says so. The Git name is allowed only as part of the app's ID, as the company name that Tauri makes from that ID, and in the exact credit lines of the committed notices and license. Two other texts are allowed anywhere: a public credit in OpenSSL code and the example address in the light setup box. They are in `PUBLIC_TEXT` in the script. Text inside compressed data is seen only in ZIP files and in Studio's own interface files.
- `run` copies the package to a folder with spaces and hides development tools. It uses a scratch library and simulated capture, makes a real cut and export, and with `--window` renders a movie in the hidden desktop window. `--window` needs Playwright for Python. It notes every program that starts, and samples the libraries they load. **It does not see which files are read.** The result is always saved in `run.json`, also after a failure. If a hidden folder cannot be renamed back, the message gives its present name.
- `advisories` uses the newest list that cargo-deny or cargo-audit saved on this PC. **It is not an online check.** A list more than 30 days old does not pass unless you add `--allow-old-list`. It covers Rust crates only, not OBS, Chromium, Qt, Python, OpenSSL, SQLite or FFmpeg.
- `notices` passes when every shipped component and crate has its own line in `THIRD_PARTY_NOTICES.md`, and the text of each license is in the notices or in the `licenses` folder. A line looks like this: `- zlib 1.3.1.0: Zlib.` Naming something in a sentence does not count. `--draft` writes the lines for a person to review. A line with "to be confirmed" in it does not count. The check does not read each project's own copyright line, and it does not know about libraries compiled into other libraries, such as bzip2 inside Python.

Run the tests for the scripts with `python scripts/verify_build.py test` and `python scripts/verify_dependencies.py test`.

## When two packages differ

Compare `toolchain` in the two manifests first. The same commit gives the same programs only with the same Rust, linker, Windows SDK and LLVM. Then look at the files that `compare` names.

The hash of the ZIP also depends on how it was compressed. The Python inside the package makes the ZIP, so your own Python does not matter. Whether its compression gives the same bytes on every processor has not been tested. If only the ZIP differs, compare the unpacked files.

## Setting up a PC to use Studio

`python scripts/verify_dependencies.py tools --package APP --try` reports each of these and says what to do. These scripts are not in the package, so a person who only has the app does not see this help.

| Item | Needed? | Setup |
| --- | --- | --- |
| Microsoft WebView2 | Yes | Windows 11 has it. On Windows 10, install the WebView2 Runtime from Microsoft |
| Visual C++ runtime | Yes, for capture and the assistant connector | Install the Microsoft Visual C++ Redistributable for x64. The package does not contain it for these parts |
| Blender 5 | Only for 3D scenes | Install it in its normal place, then open Studio again |
| Graphics encoder | No | Update the graphics driver. Without one, Studio uses the processor |
| Speech model | Not used | This version cannot caption speech, so there is nothing to set up |

`--try` proves that FFmpeg can use an encoder. It does not prove that recording in Studio can.

## What still needs a second, clean PC

A test on the PC that built the app cannot settle these:

1. Starting capture and the assistant connector without the Visual C++ runtime, and after installing it.
2. Starting the window without WebView2, and with an older WebView2.
3. Real recording through the OBS files, with a camera and a microphone.
4. NVIDIA, AMD and Intel encoders in a real recording.
5. The Windows warning for a downloaded app that is not signed.
6. A Windows account with other than basic Latin letters, and an account without administrator rights.
7. Whether any part reads a file that only a development PC has.
8. Building the same commit there and comparing the two manifests and ZIP files.

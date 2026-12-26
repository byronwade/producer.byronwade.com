"""Release archives made by Python's own zip writer, good and hostile. Usage: pack.py KIND OUT [ARGS]"""
import os, sys, zipfile, warnings
warnings.simplefilter('ignore')
kind, out, args = sys.argv[1], sys.argv[2], sys.argv[3:]

def total(z):
    rows = [r for r in z.infolist() if not r.is_dir()]
    print(len(rows), sum(r.file_size for r in rows))

with zipfile.ZipFile(out, 'w', zipfile.ZIP_DEFLATED, compresslevel=1) as z:
    if kind == 'folder':
        root = args[0]
        for base, dirs, files in os.walk(root):
            dirs.sort()
            for f in sorted(files):
                p = os.path.join(base, f)
                z.write(p, os.path.relpath(p, root).replace('\\', '/'))
    elif kind == 'large':
        # Like the real package: some big libraries and many small files, about half compressible.
        app, version, mb, count = args[0], args[1], int(args[2]), int(args[3])
        z.write(app, 'app.exe')
        z.writestr('version.txt', version)
        z.writestr('behaves.txt', 'well')
        big, small = 12, (mb << 20) // 5 // count
        for i in range(big):
            half = ((mb << 20) * 4 // 5 // big) // 2
            z.writestr(f'obs-runtime/bin/64bit/lib{i}.dll', os.urandom(half) + b'producer' * (half // 8))
        for i in range(count):
            z.writestr(f'obs-runtime/data/{i % 40}/file{i}.dat', os.urandom(small // 2) + bytes(small // 2))
    else:
        z.writestr('app.exe', b'x')
        if kind == 'link':
            info = zipfile.ZipInfo('data/link'); info.create_system = 3; info.external_attr = 0o120777 << 16
            z.writestr(info, '../../..')
        elif kind == 'bomb':
            with z.open('zeros.bin', 'w') as f:
                for _ in range(200): f.write(bytes(1 << 20))
        elif kind == 'many':
            for i in range(20000): z.writestr(f'{i}', b'')
        elif kind == 'names':
            for name in args:
                info = zipfile.ZipInfo('placeholder'); info.filename = name
                z.writestr(info, b'escaped')
    total(z)

"""Checks that share no code with the crate under test: only Python's standard library and OpenSSL."""
import hashlib, os, struct, subprocess, sys, tempfile


def ledger(path):
    prev, n = "0" * 64, 0
    for raw in open(path, "rb"):
        found, rest = raw.rstrip(b"\n").split(b" ", 1)
        n += 1
        if hashlib.sha256(prev.encode() + b" " + rest).hexdigest().encode() != found or int(rest.split(b" ")[0]) != n:
            sys.exit(f"entry {n} does not match")
        prev = found.decode()
    print(n, prev)


def cbor(b, i=0):
    major, low = b[i] >> 5, b[i] & 31
    i += 1
    if major == 7:
        if low in (20, 21, 22): return {20: False, 21: True, 22: None}[low], i
        size = {25: 2, 26: 4, 27: 8}[low]
        return struct.unpack({2: ">e", 4: ">f", 8: ">d"}[size], b[i:i + size])[0], i + size
    if low < 24: n = low
    elif low < 28:
        size = 1 << (low - 24)
        n, i = int.from_bytes(b[i:i + size], "big"), i + size
    else: n = None
    more = lambda k, i: b[i] != 0xFF if n is None else k < n
    if major == 0: return n, i
    if major == 1: return -1 - n, i
    if major in (2, 3):
        return (b[i:i + n] if major == 2 else b[i:i + n].decode()), i + n
    if major == 6: return cbor(b, i)
    out, k = ([] if major == 4 else {}), 0
    while more(k, i):
        v, i = cbor(b, i)
        if major == 4: out.append(v)
        else: out[v], i = cbor(b, i)
        k += 1
    return out, i + (n is None)


def boxes(b, i=0, end=None):
    end = len(b) if end is None else end
    while i < end:
        size, kind = struct.unpack(">I4s", b[i:i + 8])
        yield kind, b[i:i + size], b[i + 8:i + size]
        i += size


def superbox(body):
    parts = list(boxes(body))
    described = parts[0][2]
    label = described[17:].split(b"\0")[0].decode()
    return label, parts[1:]


def store(data):
    """Find the C2PA store: a WAV chunk named C2PA, or a PNG chunk named caBX."""
    if data[:4] == b"RIFF":
        i = 12
        while i < len(data):
            size = int.from_bytes(data[i + 4:i + 8], "little")
            if data[i:i + 4] == b"C2PA": return data[i + 8:i + 8 + size]
            i += 8 + size + size % 2
    else:
        i = 8
        while i < len(data):
            size = int.from_bytes(data[i:i + 4], "big")
            if data[i + 4:i + 8] == b"caBX": return data[i + 8:i + 8 + size]
            i += 12 + size
    sys.exit("no credentials found")


def credentials(path):
    data = open(path, "rb").read()
    _, manifests = superbox(next(boxes(store(data)))[2])
    label, parts = superbox(manifests[-1][2])  # the last manifest is the active one
    named = {superbox(p[2])[0]: p for p in parts}
    claim_bytes = superbox(named["c2pa.claim.v2"][2])[1][0][2]
    sign1 = cbor(superbox(named["c2pa.signature"][2])[1][0][2])[0]
    protected, unprotected, _, signature = sign1
    header = cbor(protected)[0]
    chain = header.get(33) or unprotected.get(33) or unprotected.get("x5chain")
    cert = chain[0] if isinstance(chain, list) else chain
    # What COSE says is signed: ["Signature1", protected, "", claim]
    text = lambda major, b: bytes([major << 5 | 25]) + struct.pack(">H", len(b)) + b if 255 < len(b) < 65536 \
        else (bytes([major << 5 | 24, len(b)]) + b if len(b) > 23 else bytes([major << 5 | len(b)]) + b)
    signed = b"\x84" + text(3, b"Signature1") + text(2, protected) + text(2, b"") + text(2, claim_bytes)
    if header[1] != -7: sys.exit("this check only knows ES256")
    def integer(b):
        b = b.lstrip(b"\0") or b"\0"
        b = b"\0" + b if b[0] > 127 else b
        return b"\x02" + bytes([len(b)]) + b
    der = integer(signature[:32]) + integer(signature[32:64])
    der = b"\x30" + bytes([len(der)]) + der
    ssl = os.environ.get("OPENSSL", "openssl")
    with tempfile.TemporaryDirectory() as d:
        put = lambda n, b: open(os.path.join(d, n), "wb").write(b)
        put("c", cert); put("s", der); put("m", signed)
        run = lambda *a: subprocess.run([ssl, *a], cwd=d, capture_output=True, text=True)
        put("k", run("x509", "-inform", "DER", "-in", "c", "-pubkey", "-noout").stdout.encode())
        r = run("dgst", "-sha256", "-verify", "k", "-signature", "s", "m")
        if r.returncode: sys.exit("OpenSSL: the signature does not match " + r.stdout + r.stderr)
    # The signature covers the claim, the claim covers each assertion, and one of those covers the file.
    claim = cbor(claim_bytes)[0]
    assertions = {superbox(b)[0]: raw[8:] for _, raw, b in superbox(named["c2pa.assertions"][2])[1]}
    listed = claim.get("created_assertions", []) + claim.get("gathered_assertions", [])
    for a in listed:
        name = a["url"].split("/")[-1]
        if hashlib.sha256(assertions[name]).digest() != a["hash"]: sys.exit(f"{name} was changed")
    hard = cbor(superbox(assertions["c2pa.hash.data"])[1][0][2])[0]
    h, at = hashlib.sha256(), 0
    for x in sorted(hard["exclusions"], key=lambda x: x["start"]):
        h.update(data[at:x["start"]])
        at = x["start"] + x["length"]
    h.update(data[at:])
    if h.digest() != hard["hash"]: sys.exit("the file was changed")
    print(len(manifests), "manifests;", len(listed), "assertions; signature and file match")


{"ledger": ledger, "credentials": credentials}[sys.argv[1]](sys.argv[2])

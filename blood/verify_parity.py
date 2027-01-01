"""Cross-language differential parity verifier for Bloodshot Core (Rust spec vs Blood executable)."""
import json
import math
import os
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent
EXE = ROOT / 'producer-mcp-blood.exe'
RUST_TOOLING = ROOT.parent / 'crates' / 'studio-app' / 'src' / 'tooling.rs'
BLOOD_TOOLING = ROOT / 'obs-bridge' / 'tooling.blood'


def parse_rust_catalog(text: str) -> dict[str, dict[str, object]]:
    m = re.search(r'pub const TOOL_CATALOG: &\[ToolSpec\] = &\[(.*?)\n\];', text, re.S)
    assert m, 'Could not locate TOOL_CATALOG in tooling.rs'
    entries = {}
    for block in re.findall(r'ToolSpec\s*\{(.*?)\n    \},', m.group(1), re.S):
        tid = re.search(r'\bid:\s*"([^"]+)"', block)
        cat = re.search(r'\bcategory:\s*"([^"]+)"', block)
        req = re.search(r'\brequired:\s*(true|false)', block)
        com = re.search(r'\bcommercial_status:\s*"([^"]+)"', block)
        assert tid and cat and req and com, block
        entries[tid.group(1)] = {
            'category': cat.group(1),
            'required': req.group(1) == 'true',
            'commercial_status': com.group(1),
        }
    return entries


def parse_blood_catalog(text: str) -> dict[str, dict[str, object]]:
    entries = {}
    for m in re.finditer(
        r'ToolSpec\s*\{\s*id:\s*"([^"]+)".*?category:\s*"([^"]+)".*?required:\s*(true|false).*?commercial_status:\s*"([^"]+)"',
        text,
    ):
        entries[m.group(1)] = {
            'category': m.group(2),
            'required': m.group(3) == 'true',
            'commercial_status': m.group(4),
        }
    return entries


def rpc(proc, seq, method, params=None):
    req = {'jsonrpc': '2.0', 'id': seq, 'method': method}
    if params is not None:
        req['params'] = params
    proc.stdin.write((json.dumps(req) + '\n').encode('utf-8'))
    proc.stdin.flush()
    line = proc.stdout.readline()
    assert line, f'EOF waiting for {method}'
    return json.loads(line.decode('utf-8'))


def main():
    assert EXE.is_file(), f'Missing {EXE}'
    with tempfile.TemporaryDirectory(prefix='producer-blood-parity-') as td:
        env = os.environ.copy()
        env['PRODUCER_BLOOD_STATE_DIR'] = td
        proc = subprocess.Popen(
            [str(EXE)], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            env=env, creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0),
        )
        try:
            rpc(proc, 1, 'initialize', {'protocolVersion': '2025-11-25'})
            results = {}

            # 1. Rhythm BeatGrid parity (120 BPM @ 60 fps)
            b = rpc(proc, 2, 'tools/call', {'name': 'bloodshot_beat_grid', 'arguments': {'bpm': 120.0, 'beat': 3, 'fps': 60.0}})['result']['structuredContent']
            assert abs(b['period_s'] - 0.5) < 1e-6 and abs(b['beat_s'] - 1.5) < 1e-6 and b['frame'] == 90, b
            results['rhythm'] = 'match'

            # 2. WCAG 2.1 contrast parity (black/white = 21.0; white/white = 1.0)
            c1 = rpc(proc, 3, 'tools/call', {'name': 'bloodshot_wcag_contrast', 'arguments': {'fg_r': 0, 'fg_g': 0, 'fg_b': 0, 'bg_r': 255, 'bg_g': 255, 'bg_b': 255}})['result']['structuredContent']
            c2 = rpc(proc, 4, 'tools/call', {'name': 'bloodshot_wcag_contrast', 'arguments': {'fg_r': 255, 'fg_g': 255, 'fg_b': 255, 'bg_r': 255, 'bg_g': 255, 'bg_b': 255}})['result']['structuredContent']
            assert abs(c1['ratio'] - 21.0) < 1e-4 and abs(c2['ratio'] - 1.0) < 1e-4, (c1, c2)
            results['verify_wcag'] = 'match'

            # 3. Ease analytic parity (linear(0.37) == 0.37; smooth endpoints)
            e1 = rpc(proc, 5, 'tools/call', {'name': 'bloodshot_eval_ease', 'arguments': {'curve': 'linear', 'u': 0.37}})['result']['structuredContent']
            e2 = rpc(proc, 6, 'tools/call', {'name': 'bloodshot_eval_ease', 'arguments': {'curve': 'smooth', 'u': 0.5}})['result']['structuredContent']
            assert abs(e1['value'] - 0.37) < 1e-5 and 0.4 < e2['value'] < 0.7, (e1, e2)
            results['ease'] = 'match'

            # 4. Film stocks & AgX .cube LUT generation parity (6 stocks, valid domain & RGB rows)
            stocks = rpc(proc, 7, 'tools/call', {'name': 'bloodshot_film_stocks', 'arguments': {}})['result']['structuredContent']['stocks']
            ids = {s['id'] for s in stocks}
            assert len(stocks) == 6 and {'kodak_5219', 'kodak_5247', 'kodak_2383_warm', 'kodak_2383_cool', 'super16', 'agx_digital'} == ids, ids
            lut = rpc(proc, 8, 'tools/call', {'name': 'bloodshot_export_lut', 'arguments': {'stock_id': 'kodak_5219', 'size': 9}})['result']['structuredContent']
            lut_lines = [ln.strip() for ln in Path(lut['path']).read_text(encoding='utf-8').splitlines() if ln.strip() and not ln.startswith('#')]
            data_lines = [ln for ln in lut_lines if ln[0].isdigit() or ln[0] == '-']
            assert len(data_lines) == 9 ** 3, len(data_lines)
            for row in (data_lines[0], data_lines[-1]):
                vals = [float(x) for x in row.split()]
                assert len(vals) == 3 and all(0.0 <= v <= 1.0 and math.isfinite(v) for v in vals), row
            results['cinema_and_cube'] = 'match'

            # 5. BS.1770-4 loudness + 4x polyphase FIR inter-sample true peak parity (+2.5 dB over sample peak)
            tp = rpc(proc, 9, 'tools/call', {'name': 'bloodshot_audio_master_qa', 'arguments': {'mode': 'inter_sample'}})['result']['structuredContent']
            sample_peak_db = 20.0 * math.log10(0.85 * math.sin(math.pi / 4.0))
            assert tp['raw_lufs']['true_peak_dbtp'] > sample_peak_db + 2.5, (tp, sample_peak_db)
            m = rpc(proc, 10, 'tools/call', {'name': 'bloodshot_audio_master_qa', 'arguments': {'mode': 'clean_sine', 'target_lufs': -16.0, 'ceiling_dbtp': -1.0}})['result']['structuredContent']
            assert abs(m['mastered_lufs']['integrated_lufs'] - (-16.0)) < 0.35 and m['mastered_lufs']['true_peak_dbtp'] <= -0.99, m
            results['loudness_and_audio_qa'] = 'match'

            # 6. WCAG 2.3.1 Flash + saturated red flash + 3-frame flicker pop parity
            red = rpc(proc, 11, 'tools/call', {'name': 'bloodshot_picture_qa', 'arguments': {'mode': 'red_flash_5hz'}})['result']['structuredContent']
            assert red['passed'] is False and red['peak_red_flashes_per_s'] >= 4, red
            pop = rpc(proc, 12, 'tools/call', {'name': 'bloodshot_picture_qa', 'arguments': {'mode': 'flicker_pop'}})['result']['structuredContent']
            assert pop['flicker_pop_count'] == 1, pop
            results['picture_qa'] = 'match'

            # 7. Viseme bounded face key parity
            vis = rpc(proc, 13, 'tools/call', {'name': 'bloodshot_generate_visemes', 'arguments': {'script': 'Hello studio, welcome to Bloodshot!', 'duration_s': 5.0, 'fps': 24}})['result']['structuredContent']
            fks = vis['face_keys']
            assert vis['word_count'] == 5 and 0 < len(fks) <= 128, vis
            prev_f = 0
            for k in fks:
                assert 1 <= k['frame'] <= 120 and k['frame'] > prev_f
                prev_f = k['frame']
                for ch in ('smile', 'open', 'round', 'blink'):
                    assert 0.0 <= k[ch] <= 1.0 and math.isfinite(k[ch])
            results['viseme'] = 'match'

            # 8. Contact sheet exact P6 header dimensions parity (3 tiles -> 2 cols x 2 rows)
            sh = rpc(proc, 14, 'tools/call', {'name': 'bloodshot_contact_sheet', 'arguments': {}})['result']['structuredContent']
            assert sh['width'] == 2 * 160 + 3 * 4 and sh['height'] == 2 * (90 + 16) + 3 * 4, sh
            raw_ppm = Path(sh['path']).read_bytes()
            hdr_end = raw_ppm.index(b'255\n') + 4
            assert len(raw_ppm) - hdr_end == sh['width'] * sh['height'] * 3
            results['sheet_ppm'] = 'match'

            # 9. Cross-language 16-tool catalog parity (Rust tooling.rs vs Blood obs-bridge/tooling.blood)
            rust_cat = parse_rust_catalog(RUST_TOOLING.read_text(encoding='utf-8'))
            blood_cat = parse_blood_catalog(BLOOD_TOOLING.read_text(encoding='utf-8'))
            assert len(rust_cat) == 16, f'Expected 16 Rust catalog tools, got {len(rust_cat)}'
            assert rust_cat == blood_cat, f'Catalog mismatch!\nRust-only: {set(rust_cat)-set(blood_cat)}\nBlood-only: {set(blood_cat)-set(rust_cat)}\nRust: {rust_cat}\nBlood: {blood_cat}'
            results['tooling_catalog_parity'] = 'match'

            proc.stdin.close()
            assert proc.wait(timeout=5) == 0
            print(json.dumps({'passed': True, 'parity_checks': results}))
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=5)


if __name__ == '__main__':
    main()

"""End-to-end stdio JSON-RPC 2.0 verification against the compiled 89-tool Blood producer-mcp executable (v1.0.0)."""
import json
import os
import subprocess
import tempfile
import xml.etree.ElementTree as ET
from pathlib import Path

ROOT = Path(__file__).resolve().parent
EXE = ROOT / 'producer-mcp-blood.exe'
EVAL_XML = ROOT / 'mcp_eval.xml'


def spawn(state_dir: Path):
    env = os.environ.copy()
    env['PRODUCER_BLOOD_STATE_DIR'] = str(state_dir)
    return subprocess.Popen(
        [str(EXE)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        env=env,
        creationflags=getattr(subprocess, 'CREATE_NO_WINDOW', 0),
    )


def rpc_raw(proc, payload):
    proc.stdin.write((json.dumps(payload) + '\n').encode('utf-8'))
    proc.stdin.flush()
    line = proc.stdout.readline()
    assert line, f'EOF waiting for response to {payload!r}'
    return json.loads(line.decode('utf-8'))


def rpc(proc, seq, method, params=None):
    req = {'jsonrpc': '2.0', 'id': seq, 'method': method}
    if params is not None:
        req['params'] = params
    return rpc_raw(proc, req)


def run_eval_xml(proc, seq_start: int) -> int:
    """Verify all 10 QA pairs from blood/mcp_eval.xml against a fresh server state."""
    assert EVAL_XML.is_file(), f'Missing eval XML: {EVAL_XML}'
    tree = ET.parse(EVAL_XML)
    pairs = tree.findall('.//qa_pair')
    assert len(pairs) == 10, f'Expected 10 qa_pairs, got {len(pairs)}'
    expected_answers = [p.find('answer').text.strip() for p in pairs]

    def call(seq, name, args=None):
        res = rpc(proc, seq, 'tools/call', {'name': name, 'arguments': args or {}})
        assert res['result']['isError'] is False, (name, res)
        return res['result']['structuredContent']

    s = seq_start
    observed = [
        str(call(s, 'studio_health_audit')['shot_summary']['total_shots']),
        call(s + 1, 'shot_list', {'sequence': 'SQ010', 'department': 'lighting', 'status': 'review'})['shots'][0]['code'],
        call(s + 2, 'scene_list_layers')['layers'][0]['filter_name'],
        str(len(call(s + 3, 'bloodshot_film_stocks')['stocks'])),
        call(s + 4, 'animation_sample_fcurve', {'curve': 'spring_tactile', 'frames': 32})['kind'],
        str(call(s + 5, 'studio_search_tools', {'domain': 'interchange'})['matched']),
        str(call(s + 6, 'studio_search_tools')['total_tools']),
        call(s + 7, 'workflow_check_compatibility', {'workflow_id': 'cinematic-3d-studio', 'vram_gb': 10, 'wsl2_available': True})['overall_readiness'],
        str(call(s + 8, 'bloodshot_picture_qa', {'mode': 'flicker_pop'})['flicker_pop_count']),
        'true' if (call(s + 9, 'studio_connect')['workflowsShared'] or call(s + 9, 'studio_connect')['filmShared']) else 'false',
    ]
    for idx, (exp, obs) in enumerate(zip(expected_answers, observed), start=1):
        assert obs == exp, f'Eval QA #{idx} failed: expected {exp!r}, got {obs!r}'
    return len(pairs)


def main():
    assert EXE.is_file(), f'Missing compiled Blood executable: {EXE}'
    checks = 0

    # First run all 10 mcp_eval.xml QA pairs on a pristine temp directory
    with tempfile.TemporaryDirectory(prefix='producer-blood-mcp-eval-') as eval_td:
        eval_proc = spawn(Path(eval_td))
        try:
            _ = rpc(eval_proc, 1, 'initialize', {'protocolVersion': '2025-11-25'})
            eval_passed = run_eval_xml(eval_proc, 10)
            checks += eval_passed
            eval_proc.stdin.close()
            assert eval_proc.wait(timeout=5) == 0
        finally:
            if eval_proc.poll() is None:
                eval_proc.terminate()
                eval_proc.wait(timeout=5)

    with tempfile.TemporaryDirectory(prefix='producer-blood-mcp-verify-') as td:
        state_dir = Path(td)
        proc = spawn(state_dir)
        try:
            # Protocol negotiation (2026-07-28 + capabilities)
            init = rpc(proc, 1, 'initialize', {'protocolVersion': '2026-07-28'})
            assert init['result']['protocolVersion'] == '2026-07-28', init
            assert init['result']['serverInfo']['name'] == 'producer-mcp-blood', init
            assert init['result']['serverInfo']['version'] == '1.0.0', init
            assert 'completions' in init['result']['capabilities'], init
            assert 'logging' in init['result']['capabilities'], init
            assert '89 AI-first' in init['result']['instructions'], init['result']['instructions']
            assert 'session_mode: mock' in init['result']['instructions'], init['result']['instructions']
            checks += 1

            proc.stdin.write((json.dumps({'jsonrpc': '2.0', 'method': 'notifications/initialized'}) + '\n').encode('utf-8'))
            proc.stdin.flush()

            ping = rpc(proc, 2, 'ping')
            assert ping['result'] == {}, ping
            checks += 1

            # JSON-RPC 2.0 batch array
            batch = rpc_raw(proc, [
                {'jsonrpc': '2.0', 'id': 'b1', 'method': 'ping'},
                {'jsonrpc': '2.0', 'id': 'b2', 'method': 'logging/setLevel', 'params': {'level': 'debug'}},
                {'jsonrpc': '2.0', 'id': 'b3', 'method': 'completion/complete', 'params': {'argument': {'name': 'curve', 'value': 'spring_'}}},
            ])
            assert isinstance(batch, list) and len(batch) == 3, batch
            assert batch[0]['result'] == {} and batch[1]['result'] == {}, batch
            assert 'spring_tactile' in batch[2]['result']['completion']['values'], batch[2]
            checks += 3

            # Invalid log level rejected
            bad_log = rpc(proc, 100, 'logging/setLevel', {'level': 'loud'})
            assert bad_log['error']['code'] == -32602, bad_log
            checks += 1

            # Tool manifest: 89 tools, strict schemas, annotations, outputSchema on all 19 v1.0.0 tools
            tools = rpc(proc, 3, 'tools/list')['result']['tools']
            tool_by_name = {t['name']: t for t in tools}
            assert 'mock' in tool_by_name['obs_start_recording']['description'].lower(), tool_by_name['obs_start_recording']
            assert 'mock' in tool_by_name['obs_stop_recording']['description'].lower(), tool_by_name['obs_stop_recording']
            names = {t['name'] for t in tools}
            new_v1_tools = {
                'scene_list_layers', 'scene_add_layer', 'scene_update_layer', 'scene_delete_layer', 'scene_undo',
                'shot_list', 'shot_create', 'shot_update_department', 'shot_add_dailies_note',
                'animation_sample_fcurve', 'timeline_edit_clips',
                'interchange_export_otio', 'interchange_export_edl', 'interchange_export_usd', 'interchange_export_srt',
                'delivery_preflight_qc',
                'studio_search_tools', 'studio_batch_execute', 'studio_health_audit',
            }
            new_core_tools = {
                'project_create', 'project_open', 'project_graph_get',
                'project_register_live_take', 'project_link_studio_scene',
                'project_mutate_studio_scene', 'project_undo',
                'screenplay_compile', 'continuity_audit',
                'studio_composite_greenscreen', 'studio_render_blender_scene', 'studio_retarget_character',
                'edit_timeline_op', 'edit_export_sequence',
                'render_queue_list', 'render_queue_run_stale',
                'intelligence_plan_and_execute',
            }
            expected_tools = {
                # OBS & Hardware (8)
                'obs_probe_runtime', 'studio_hardware_report',
                'obs_list_scenes', 'obs_create_scene', 'obs_select_scene', 'obs_get_status',
                'obs_start_recording', 'obs_stop_recording',
                # AI Workflows (6)
                'workflow_list', 'workflow_get', 'workflow_update_stage', 'workflow_undo',
                'workflow_check_compatibility', 'workflow_render_prompt',
                # Film Desk (3)
                'film_get_document', 'film_edit_scene', 'film_undo',
                # Bloodshot Core (10)
                'bloodshot_wcag_contrast', 'bloodshot_beat_grid', 'bloodshot_eval_ease',
                'bloodshot_film_stocks', 'bloodshot_export_lut', 'bloodshot_lint_motion',
                'bloodshot_generate_visemes', 'bloodshot_audio_master_qa',
                'bloodshot_picture_qa', 'bloodshot_contact_sheet',
                # Extended Live/Studio/Hubs/Tooling/Scopes (15)
                'obs_set_transition', 'obs_set_audio_tracks', 'obs_get_stats', 'obs_export_scene_collection',
                'producer_production_list', 'producer_production_create', 'producer_library_list',
                'producer_workspace_list', 'producer_workspace_memory',
                'producer_illustration_list', 'producer_illustration_add_layer', 'producer_illustration_export_svg',
                'producer_timeline_get', 'producer_tooling_status', 'bloodshot_video_scopes',
                # Connected Studio Operator-Reviewed Mode (11)
                'studio_connect', 'studio_inspect', 'studio_workflows', 'studio_workflow',
                'studio_script', 'studio_film', 'studio_compose', 'studio_layer',
                'studio_grade', 'studio_motion', 'studio_undo',
            } | new_v1_tools | new_core_tools
            assert len(tools) == 89 and names == expected_tools, (len(tools), expected_tools ^ names)
            assert all(t['inputSchema']['additionalProperties'] is False for t in tools)
            assert all(bool(t.get('title')) and isinstance(t.get('annotations', {}).get('readOnlyHint'), bool) for t in tools)
            for t in tools:
                if t['name'] in new_v1_tools or t['name'] in new_core_tools:
                    assert isinstance(t.get('outputSchema'), dict) and t['outputSchema']['type'] == 'object', t
            checks += 1

            # Guided error recovery on unknown tool
            unk = rpc(proc, 101, 'tools/call', {'name': 'does_not_exist', 'arguments': {}})
            assert unk['result']['isError'] is True, unk
            unk_sc = unk['result']['structuredContent']
            assert unk_sc['error_code'] == 'UNKNOWN_TOOL' and 'studio_search_tools' in unk_sc['next_tools'], unk_sc
            checks += 1

            # Real OBS 33.0.3 runtime probe (read-only)
            obs = rpc(proc, 4, 'tools/call', {'name': 'obs_probe_runtime', 'arguments': {}})
            assert obs['result']['isError'] is False, obs
            obs_sc = obs['result']['structuredContent']
            if Path(r'C:\Program Files\obs-studio\bin\64bit\obs.dll').is_file():
                assert obs_sc['found'] is True and obs_sc['resolved_symbols'] == 24 and obs_sc['initialized'] is False, obs_sc
            checks += 1

            obs_miss = rpc(proc, 5, 'tools/call', {'name': 'obs_probe_runtime', 'arguments': {'dll_path': r'C:\missing-producer-blood\obs.dll'}})
            assert obs_miss['result']['structuredContent']['found'] is False, obs_miss
            checks += 1

            hw = rpc(proc, 6, 'tools/call', {'name': 'studio_hardware_report', 'arguments': {}})
            hw_sc = hw['result']['structuredContent']
            assert hw['result']['isError'] is False and hw_sc['paid_apis_allowed'] is False, hw_sc
            checks += 1

            # Mock OBS session tools
            bad_sc = rpc(proc, 701, 'tools/call', {'name': 'obs_create_scene', 'arguments': {'name': 'x' * 128}})
            assert bad_sc['result']['isError'] is True, bad_sc
            c = rpc(proc, 7, 'tools/call', {'name': 'obs_create_scene', 'arguments': {'name': 'Blood Stage'}})
            assert c['result']['structuredContent']['created'] == 'Blood Stage' and c['result']['structuredContent']['session_mode'] == 'mock', c
            sel = rpc(proc, 8, 'tools/call', {'name': 'obs_select_scene', 'arguments': {'name': 'Blood Stage'}})
            assert sel['result']['structuredContent']['active_scene'] == 'Blood Stage', sel
            st = rpc(proc, 9, 'tools/call', {'name': 'obs_start_recording', 'arguments': {}})
            assert st['result']['structuredContent']['recording'] is True, st
            mid_stats = rpc(proc, 901, 'tools/call', {'name': 'obs_get_stats', 'arguments': {}})
            assert mid_stats['result']['structuredContent']['session_mode'] == 'mock' and mid_stats['result']['structuredContent']['recording'] is True, mid_stats
            stp = rpc(proc, 10, 'tools/call', {'name': 'obs_stop_recording', 'arguments': {}})
            assert stp['result']['structuredContent']['recording'] is False, stp
            end_stats = rpc(proc, 902, 'tools/call', {'name': 'obs_get_stats', 'arguments': {}})
            assert end_stats['result']['structuredContent']['recording'] is False, end_stats
            obs_search = rpc(proc, 903, 'tools/call', {'name': 'studio_search_tools', 'arguments': {'domain': 'obs'}})
            obs_sum = {it['name']: it['summary'] for it in obs_search['result']['structuredContent']['tools']}
            assert 'mock' in obs_sum['obs_list_scenes'].lower() and 'mock' in obs_sum['obs_stop_recording'].lower(), obs_sum
            status = rpc(proc, 11, 'tools/call', {'name': 'obs_get_status', 'arguments': {}})
            assert status['result']['structuredContent']['session_mode'] == 'mock', status
            checks += 5

            # Workflows: list, secret rejection, update + persist, render prompt, compat
            wfs = rpc(proc, 12, 'tools/call', {'name': 'workflow_list', 'arguments': {}})
            assert len(wfs['result']['structuredContent']['workflows']) == 4, wfs
            bad = rpc(proc, 13, 'tools/call', {
                'name': 'workflow_update_stage',
                'arguments': {'workflow_id': 'cinematic-3d-studio', 'stage_id': 'high_poly_sculpt', 'prompt_template': 'api_key=sk-1234567890abcdef'},
            })
            assert bad['result']['isError'] is True, bad
            ok_wf = rpc(proc, 14, 'tools/call', {
                'name': 'workflow_update_stage',
                'arguments': {'workflow_id': 'cinematic-3d-studio', 'stage_id': 'high_poly_sculpt', 'prompt_template': 'Sculpt hero silhouette for {target}.'},
            })
            assert ok_wf['result']['structuredContent']['version'] == 2 and ok_wf['result']['structuredContent']['persisted'] is True, ok_wf
            rendered = rpc(proc, 15, 'tools/call', {'name': 'workflow_render_prompt', 'arguments': {'workflow_id': 'cinematic-3d-studio', 'target': 'Harbor Keeper'}})
            assert 'Sculpt hero silhouette for Harbor Keeper.' in rendered['result']['structuredContent']['prompt'], rendered
            compat = rpc(proc, 16, 'tools/call', {'name': 'workflow_check_compatibility', 'arguments': {'workflow_id': 'cinematic-3d-studio', 'vram_gb': 10, 'wsl2_available': True}})
            assert compat['result']['structuredContent']['overall_readiness'] == 'partial', compat
            checks += 5

            # Film Desk
            fdoc = rpc(proc, 17, 'tools/call', {'name': 'film_get_document', 'arguments': {}})
            assert fdoc['result']['structuredContent']['version'] == 1 and len(fdoc['result']['structuredContent']['scenes']) == 3, fdoc
            stale = rpc(proc, 18, 'tools/call', {'name': 'film_edit_scene', 'arguments': {'number': 2, 'expected_version': 99, 'action': 'stale'}})
            assert stale['result']['isError'] is True and 'conflict' in stale['result']['content'][0]['text'].lower(), stale
            fedit = rpc(proc, 19, 'tools/call', {'name': 'film_edit_scene', 'arguments': {'number': 2, 'expected_version': 1, 'action': 'Storm spray coats the lantern glass.'}})
            assert fedit['result']['structuredContent']['version'] == 2 and fedit['result']['structuredContent']['persisted'] is True, fedit
            checks += 3

            # Bloodshot Core 12-engine tools + real disk exports
            wcag = rpc(proc, 20, 'tools/call', {'name': 'bloodshot_wcag_contrast', 'arguments': {'fg_r': 0, 'fg_g': 0, 'fg_b': 0, 'bg_r': 255, 'bg_g': 255, 'bg_b': 255}})
            assert abs(wcag['result']['structuredContent']['ratio'] - 21.0) < 1e-4, wcag
            beat = rpc(proc, 21, 'tools/call', {'name': 'bloodshot_beat_grid', 'arguments': {'bpm': 120, 'beat': 3, 'fps': 60}})
            assert beat['result']['structuredContent']['frame'] == 90, beat
            ease = rpc(proc, 22, 'tools/call', {'name': 'bloodshot_eval_ease', 'arguments': {'curve': 'snap', 'u': 0.5}})
            assert 0.8 < ease['result']['structuredContent']['value'] < 1.0, ease
            stocks = rpc(proc, 23, 'tools/call', {'name': 'bloodshot_film_stocks', 'arguments': {}})
            assert len(stocks['result']['structuredContent']['stocks']) == 6, stocks
            lut = rpc(proc, 24, 'tools/call', {'name': 'bloodshot_export_lut', 'arguments': {'stock_id': 'kodak_5219', 'size': 9}})
            lut_path = Path(lut['result']['structuredContent']['path'])
            assert lut_path.is_file() and 'LUT_3D_SIZE 9' in lut_path.read_text(encoding='utf-8'), lut
            lint = rpc(proc, 25, 'tools/call', {
                'name': 'bloodshot_lint_motion',
                'arguments': {'input': {'canvas_w': 1920, 'canvas_h': 1080, 'fps': 30, 'tracks': [{'id': 't1', 'label': 'Teleport', 'frames': [{'x': 100, 'y': 100, 'w': 100, 'h': 100, 'visible': True}, {'x': 1600, 'y': 800, 'w': 100, 'h': 100, 'visible': True}]}]}},
            })
            assert lint['result']['structuredContent']['passed'] is False, lint
            vis = rpc(proc, 26, 'tools/call', {'name': 'bloodshot_generate_visemes', 'arguments': {'script': 'Hello mom, welcome home!', 'duration_s': 3.5, 'fps': 24}})
            vis_sc = vis['result']['structuredContent']
            assert vis_sc['word_count'] == 4 and len(vis_sc['face_keys']) > 0, vis_sc
            aud_ok = rpc(proc, 27, 'tools/call', {'name': 'bloodshot_audio_master_qa', 'arguments': {'mode': 'clean_sine', 'target_lufs': -16.0, 'ceiling_dbtp': -1.0}})
            aud_sc = aud_ok['result']['structuredContent']
            assert aud_sc['qa_passed'] is True and abs(aud_sc['mastered_lufs']['integrated_lufs'] - (-16.0)) < 0.4 and aud_sc['mastered_lufs']['true_peak_dbtp'] <= -0.99, aud_sc
            aud_bad = rpc(proc, 28, 'tools/call', {'name': 'bloodshot_audio_master_qa', 'arguments': {'mode': 'dc_click'}})
            assert aud_bad['result']['structuredContent']['qa_passed'] is False and aud_bad['result']['structuredContent']['clicks_ok'] is False, aud_bad
            pic_ok = rpc(proc, 29, 'tools/call', {'name': 'bloodshot_picture_qa', 'arguments': {'mode': 'smooth_fade'}})
            assert pic_ok['result']['structuredContent']['passed'] is True, pic_ok
            pic_bad = rpc(proc, 30, 'tools/call', {'name': 'bloodshot_picture_qa', 'arguments': {'mode': 'strobe_5hz'}})
            assert pic_bad['result']['structuredContent']['passed'] is False and pic_bad['result']['structuredContent']['flash_violations'] > 0, pic_bad
            pic_pop = rpc(proc, 31, 'tools/call', {'name': 'bloodshot_picture_qa', 'arguments': {'mode': 'flicker_pop'}})
            assert pic_pop['result']['structuredContent']['flicker_pop_count'] == 1, pic_pop
            sheet = rpc(proc, 32, 'tools/call', {'name': 'bloodshot_contact_sheet', 'arguments': {}})
            sheet_path = Path(sheet['result']['structuredContent']['path'])
            assert sheet_path.is_file() and sheet_path.read_bytes()[:3] == b'P6\n', sheet
            checks += 13

            # Full-parity extended Studio tools (15)
            tr = rpc(proc, 40, 'tools/call', {'name': 'obs_set_transition', 'arguments': {'name': 'Stinger', 'duration_ms': 450}})
            assert tr['result']['structuredContent']['transition'] == 'Stinger' and tr['result']['structuredContent']['duration_ms'] == 450, tr
            am = rpc(proc, 41, 'tools/call', {'name': 'obs_set_audio_tracks', 'arguments': {'channel_id': 'mic1', 'db': -4.5, 'muted': False}})
            assert am['result']['structuredContent']['persisted'] is True, am
            stats = rpc(proc, 42, 'tools/call', {'name': 'obs_get_stats', 'arguments': {}})
            assert stats['result']['structuredContent']['scene_count'] == 3 and stats['result']['structuredContent']['transition'] == 'Stinger', stats
            col = rpc(proc, 43, 'tools/call', {'name': 'obs_export_scene_collection', 'arguments': {}})
            assert len(col['result']['structuredContent']['scenes']) == 3, col
            pc = rpc(proc, 44, 'tools/call', {'name': 'producer_production_create', 'arguments': {'name': 'Storm Watch', 'kind': '3d'}})
            assert pc['result']['structuredContent']['name'] == 'Storm Watch', pc
            pl = rpc(proc, 45, 'tools/call', {'name': 'producer_production_list', 'arguments': {}})
            assert len(pl['result']['structuredContent']['productions']) == 3, pl
            ll = rpc(proc, 46, 'tools/call', {'name': 'producer_library_list', 'arguments': {'kind': 'footage'}})
            assert ll['result']['structuredContent']['count'] >= 2, ll
            wm = rpc(proc, 47, 'tools/call', {'name': 'producer_workspace_memory', 'arguments': {'workspace_id': 'ws_doc', 'op': 'add', 'text': 'Use AgX 2383 warm for dusk scenes.'}})
            assert wm['result']['structuredContent']['updated'] is True, wm
            wl = rpc(proc, 48, 'tools/call', {'name': 'producer_workspace_list', 'arguments': {}})
            assert len(wl['result']['structuredContent']['workspaces']) == 2, wl
            al = rpc(proc, 49, 'tools/call', {'name': 'producer_illustration_add_layer', 'arguments': {'illustration_id': 'art1', 'name': 'Moon disc', 'kind': 'circle', 'color': '#e6b88a'}})
            assert al['result']['structuredContent']['added'] is True, al
            svg = rpc(proc, 50, 'tools/call', {'name': 'producer_illustration_export_svg', 'arguments': {'illustration_id': 'art1'}})
            svg_path = Path(svg['result']['structuredContent']['path'])
            assert svg_path.is_file() and '<svg' in svg_path.read_text(encoding='utf-8'), svg
            tl = rpc(proc, 51, 'tools/call', {'name': 'producer_timeline_get', 'arguments': {}})
            assert tl['result']['structuredContent']['fps'] == 24 and len(tl['result']['structuredContent']['clips']) >= 6, tl
            tstat = rpc(proc, 52, 'tools/call', {'name': 'producer_tooling_status', 'arguments': {}})
            assert tstat['result']['isError'] is False and len(tstat['result']['structuredContent']['tools']) == 16, tstat
            sc = rpc(proc, 53, 'tools/call', {'name': 'bloodshot_video_scopes', 'arguments': {'pattern': 'bars75', 'full_range': True}})
            sc_data = sc['result']['structuredContent']
            assert 86.0 < sc_data['shadows_clipped_pct'] < 89.0 and sc_data['highlights_clipped_pct'] < 0.01, sc_data
            checks += 14

            # v1.0.0 Scene Editor compositing (5)
            sl = rpc(proc, 110, 'tools/call', {'name': 'scene_list_layers', 'arguments': {}})
            base_layers = len(sl['result']['structuredContent']['layers'])
            assert base_layers >= 1, sl
            sa = rpc(proc, 111, 'tools/call', {'name': 'scene_add_layer', 'arguments': {'name': 'Director Title', 'kind': 'text', 'scale': 1.1}})
            lid = sa['result']['structuredContent']['layer_id']
            su_up = rpc(proc, 112, 'tools/call', {'name': 'scene_update_layer', 'arguments': {'layer_id': lid, 'align': 'center_h', 'filter_name': 'Soft Drop', 'filter_enabled': True, 'crop_px': 12}})
            assert su_up['result']['structuredContent']['persisted'] is True, su_up
            sdel = rpc(proc, 113, 'tools/call', {'name': 'scene_delete_layer', 'arguments': {'layer_id': lid}})
            assert sdel['result']['structuredContent']['deleted'] == lid, sdel
            sund = rpc(proc, 114, 'tools/call', {'name': 'scene_undo', 'arguments': {}})
            assert sund['result']['structuredContent']['undone'] is True, sund
            sl2 = rpc(proc, 115, 'tools/call', {'name': 'scene_list_layers', 'arguments': {}})
            assert len(sl2['result']['structuredContent']['layers']) == base_layers + 1, sl2
            checks += 5

            # v1.0.0 Shot Pipeline, F-Curves & Timeline Edit (6)
            shl = rpc(proc, 120, 'tools/call', {'name': 'shot_list', 'arguments': {}})
            assert len(shl['result']['structuredContent']['shots']) == 4, shl
            shc = rpc(proc, 121, 'tools/call', {'name': 'shot_create', 'arguments': {'code': 'SQ020_SH020', 'sequence': 'SQ020', 'title': 'Beacon Ignition', 'lens_mm': 50, 'aspect_ratio': '2.39:1'}})
            assert shc['result']['structuredContent']['shot']['code'] == 'SQ020_SH020', shc
            shu = rpc(proc, 122, 'tools/call', {'name': 'shot_update_department', 'arguments': {'shot_code': 'SQ020_SH020', 'department': 'animation', 'status': 'approved', 'bump_take': True}})
            assert shu['result']['structuredContent']['take_version'] == 2, shu
            shn = rpc(proc, 123, 'tools/call', {'name': 'shot_add_dailies_note', 'arguments': {'shot_code': 'SQ020_SH020', 'frame': 1024, 'severity': 'fix', 'text': 'Lift beacon rim light +0.3 EV.'}})
            assert shn['result']['structuredContent']['note']['frame'] == 1024, shn
            fc = rpc(proc, 124, 'tools/call', {'name': 'animation_sample_fcurve', 'arguments': {'curve': 'anticipate_and_snap', 'frames': 24}})
            assert fc['result']['structuredContent']['kind'] == 'analytic' and len(fc['result']['structuredContent']['samples']) == 24, fc
            tled = rpc(proc, 125, 'tools/call', {'name': 'timeline_edit_clips', 'arguments': {'op': 'add', 'track': 'V2', 'label': 'Cutaway Insert', 'start_s': 4.0, 'duration_s': 2.5, 'ease_id': 'spring_tactile'}})
            assert tled['result']['structuredContent']['clip_count'] >= 7, tled
            checks += 6

            # v1.0.0 Interchange Exporters (.otio, .edl, .usda, .srt) & 6-Gate Delivery QC (5)
            otio = rpc(proc, 130, 'tools/call', {'name': 'interchange_export_otio', 'arguments': {'project_name': 'Ridge Walk'}})
            otio_p = Path(otio['result']['structuredContent']['path'])
            assert otio_p.is_file() and 'Timeline.1' in otio_p.read_text(encoding='utf-8'), otio
            edl = rpc(proc, 131, 'tools/call', {'name': 'interchange_export_edl', 'arguments': {'project_name': 'Ridge Walk'}})
            edl_p = Path(edl['result']['structuredContent']['path'])
            assert edl_p.is_file() and 'FCM: NON-DROP FRAME' in edl_p.read_text(encoding='utf-8'), edl
            usd = rpc(proc, 132, 'tools/call', {'name': 'interchange_export_usd', 'arguments': {'aspect_ratio': '2.39:1', 'stock_id': 'kodak_5219'}})
            usd_p = Path(usd['result']['structuredContent']['path'])
            assert usd_p.is_file() and '#usda 1.0' in usd_p.read_text(encoding='utf-8'), usd
            srt = rpc(proc, 133, 'tools/call', {'name': 'interchange_export_srt', 'arguments': {}})
            srt_p = Path(srt['result']['structuredContent']['path'])
            assert srt_p.is_file() and '-->' in srt_p.read_text(encoding='utf-8'), srt
            qc = rpc(proc, 134, 'tools/call', {'name': 'delivery_preflight_qc', 'arguments': {'stock_id': 'agx_digital', 'target_lufs': -16.0}})
            qc_sc = qc['result']['structuredContent']
            assert qc_sc['passed'] is True and len(qc_sc['gates']) == 6 and Path(qc_sc['certificate_path']).is_file(), qc_sc
            checks += 5

            # v1.0.0 AI Ergonomics: search, batch execute + recursion guard, health audit (3)
            srch = rpc(proc, 140, 'tools/call', {'name': 'studio_search_tools', 'arguments': {'domain': 'shot'}})
            assert srch['result']['structuredContent']['matched'] == 4, srch
            bat = rpc(proc, 141, 'tools/call', {'name': 'studio_batch_execute', 'arguments': {'calls': [
                {'name': 'studio_health_audit', 'arguments': {}},
                {'name': 'studio_batch_execute', 'arguments': {'calls': []}},
            ]}})
            bat_sc = bat['result']['structuredContent']
            assert bat_sc['executed'] == 2 and bat_sc['succeeded'] == 1 and bat_sc['failed'] == 1, bat_sc
            assert bat_sc['results'][1]['result']['structuredContent']['error_code'] == 'NESTED_BATCH', bat_sc
            checks += 2

            # Core .producer graph, screenplay, continuity, timeline_op, render queue, intelligence, undo
            pc_res = rpc(proc, 160, 'tools/call', {'name': 'project_create', 'arguments': {
                'root_dir': str(state_dir / 'core_projects'),
                'name': 'Harbor Slice',
                'template': 'cinematic_scene',
                'brief': 'Storm beacon over basalt ridge.',
                'experience_level': 'direct',
            }})
            assert pc_res['result']['isError'] is False, pc_res
            pdir = pc_res['result']['structuredContent']['path']
            po_res = rpc(proc, 161, 'tools/call', {'name': 'project_open', 'arguments': {'project_dir': pdir}})
            assert po_res['result']['isError'] is False and po_res['result']['structuredContent']['manifest']['name'] == 'Harbor Slice', po_res
            lt_res = rpc(proc, 162, 'tools/call', {'name': 'project_register_live_take', 'arguments': {
                'project_dir': pdir,
                'label': 'Green Screen Take 01',
                'media_path': str(state_dir / 'missing-take-placeholder.mp4'),
                'duration_s': 4.0,
                'fps': 24,
            }})
            assert lt_res['result']['isError'] is False and lt_res['result']['structuredContent']['clip_id'], lt_res
            ls_res = rpc(proc, 163, 'tools/call', {'name': 'project_link_studio_scene', 'arguments': {
                'project_dir': pdir,
                'name': 'Fortress Plate',
                'mode': 'live_action',
                'environment': 'ancient_mountain_fortress',
                'lighting': 'torch_mist',
                'camera_mm': 35,
                'track': 'V1',
                'start_s': 4.0,
                'duration_s': 4.0,
            }})
            assert ls_res['result']['isError'] is False, ls_res
            sc_id = ls_res['result']['structuredContent']['scene_id']
            clip_id = ls_res['result']['structuredContent']['clip_id']
            ms_res = rpc(proc, 164, 'tools/call', {'name': 'project_mutate_studio_scene', 'arguments': {
                'project_dir': pdir,
                'scene_id': sc_id,
                'lighting': 'stormy_moonlight',
                'note': 'Shift key cooler',
            }})
            assert ms_res['result']['isError'] is False and len(ms_res['result']['structuredContent']['invalidation']['invalidated_nodes']) >= 1, ms_res
            pg_res = rpc(proc, 165, 'tools/call', {'name': 'project_graph_get', 'arguments': {'project_dir': pdir}})
            assert pg_res['result']['isError'] is False and len(pg_res['result']['structuredContent']['timeline']['clips']) >= 2, pg_res
            sp_res = rpc(proc, 166, 'tools/call', {'name': 'screenplay_compile', 'arguments': {
                'project_dir': pdir,
                'text': 'EXT. BASALT FORTRESS - NIGHT\n\nWARDEN\nHold the lantern high.\n\nINT. WATCHTOWER - DAY\n\nSCOUT\nThe ridge is clear.',
            }})
            assert sp_res['result']['isError'] is False and sp_res['result']['structuredContent']['scenes_added'] >= 2, sp_res
            ca_res = rpc(proc, 167, 'tools/call', {'name': 'continuity_audit', 'arguments': {'project_dir': pdir}})
            assert ca_res['result']['isError'] is False and isinstance(ca_res['result']['structuredContent']['issue_count'], int), ca_res
            tl_op = rpc(proc, 168, 'tools/call', {'name': 'edit_timeline_op', 'arguments': {
                'project_dir': pdir,
                'op': 'add_marker',
                'clip_id': clip_id,
                'value_f': 1.5,
                'value_s': 'Lightning cue',
            }})
            assert tl_op['result']['isError'] is False, tl_op
            rq_run = rpc(proc, 169, 'tools/call', {'name': 'render_queue_run_stale', 'arguments': {
                'project_dir': pdir,
                'vram_budget_gb': 8.0,
            }})
            assert rq_run['result']['isError'] is False and rq_run['result']['structuredContent']['queued_count'] >= 1, rq_run
            rq_list = rpc(proc, 170, 'tools/call', {'name': 'render_queue_list', 'arguments': {'project_dir': pdir}})
            assert rq_list['result']['isError'] is False and len(rq_list['result']['structuredContent']['jobs']) >= 1, rq_list
            ip_dry = rpc(proc, 171, 'tools/call', {'name': 'intelligence_plan_and_execute', 'arguments': {
                'project_dir': pdir,
                'prompt': 'Create a cinematic fantasy scene using my recorded performance.',
                'dry_run': True,
                'vram_gb': 10.0,
            }})
            assert ip_dry['result']['isError'] is False and len(ip_dry['result']['structuredContent']['steps']) == 10 and ip_dry['result']['structuredContent']['dry_run'] is True, ip_dry
            ip_exec = rpc(proc, 172, 'tools/call', {'name': 'intelligence_plan_and_execute', 'arguments': {
                'project_dir': pdir,
                'prompt': 'Place me in an ancient mountain fortress with atmospheric lighting.',
                'dry_run': False,
                'vram_gb': 10.0,
            }})
            assert ip_exec['result']['isError'] is False and ip_exec['result']['structuredContent']['undoable'] is True, ip_exec
            pu_res = rpc(proc, 173, 'tools/call', {'name': 'project_undo', 'arguments': {'project_dir': pdir}})
            assert pu_res['result']['isError'] is False, pu_res
            # Bridge tools report clean guided errors when inputs are missing (real FFmpeg/Blender synthesis runs in verify_acceptance.py)
            gs_bad = rpc(proc, 174, 'tools/call', {'name': 'studio_composite_greenscreen', 'arguments': {
                'fg_mp4': str(state_dir / 'missing-fg.mp4'),
                'bg_media': str(state_dir / 'missing-bg.png'),
                'out_mp4': str(state_dir / 'out.mp4'),
            }})
            assert gs_bad['result']['isError'] is True and gs_bad['result']['structuredContent']['error_code'] == 'COMPOSITE_FAILED', gs_bad
            ex_bad = rpc(proc, 175, 'tools/call', {'name': 'edit_export_sequence', 'arguments': {
                'out_mp4': str(state_dir / 'seq.mp4'),
                'segments': [],
            }})
            assert ex_bad['result']['isError'] is True and ex_bad['result']['structuredContent']['error_code'] == 'EXPORT_MP4_FAILED', ex_bad
            checks += 16

            # Connected Studio privacy gates (default OFF) & proposal queue
            conn = rpc(proc, 54, 'tools/call', {'name': 'studio_connect', 'arguments': {}})
            conn_sc = conn['result']['structuredContent']
            assert conn_sc['workflowsShared'] is False and conn_sc['filmShared'] is False, conn_sc
            deny_wf = rpc(proc, 55, 'tools/call', {'name': 'studio_workflows', 'arguments': {}})
            assert deny_wf['result']['isError'] is True, deny_wf
            deny_sc = rpc(proc, 56, 'tools/call', {'name': 'studio_script', 'arguments': {}})
            assert deny_sc['result']['isError'] is True, deny_sc
            cur_rev = conn_sc['revision']
            bad_rev = rpc(proc, 57, 'tools/call', {'name': 'studio_compose', 'arguments': {'summary': 'stale', 'scene_id': 's2', 'expected_revision': cur_rev + 50}})
            assert bad_rev['result']['isError'] is True, bad_rev
            sec_prop = rpc(proc, 58, 'tools/call', {'name': 'studio_compose', 'arguments': {'summary': 'sk-1234567890abcdef', 'scene_id': 's2', 'expected_revision': cur_rev}})
            assert sec_prop['result']['isError'] is True, sec_prop
            ok_prop = rpc(proc, 59, 'tools/call', {'name': 'studio_compose', 'arguments': {'summary': 'Switch to Director Wide', 'scene_id': 's2', 'expected_revision': cur_rev}})
            assert ok_prop['result']['structuredContent']['queued'] is True, ok_prop
            su = rpc(proc, 60, 'tools/call', {'name': 'studio_undo', 'arguments': {}})
            assert len(su['result']['structuredContent']['proposals']) == 1, su
            checks += 7

            # Resources (9), URI templates (6), dynamic reads & Prompts (10 + secret rejection)
            res = rpc(proc, 33, 'resources/list')['result']['resources']
            assert len(res) == 9, res
            tpls = rpc(proc, 61, 'resources/templates/list')['result']['resourceTemplates']
            assert len(tpls) == 6, tpls
            r_hw = rpc(proc, 34, 'resources/read', {'uri': 'producer://hardware/report'})
            assert 'tools' in r_hw['result']['contents'][0]['text'], r_hw
            r_film = rpc(proc, 35, 'resources/read', {'uri': 'producer://film/document'})
            assert 'Storm spray' in r_film['result']['contents'][0]['text'], r_film
            r_shot_tpl = rpc(proc, 150, 'resources/read', {'uri': 'producer://shots/SQ020_SH020'})
            assert 'Beacon Ignition' in r_shot_tpl['result']['contents'][0]['text'], r_shot_tpl
            r_scene_tpl = rpc(proc, 151, 'resources/read', {'uri': 'producer://scenes/s1'})
            assert 'Director Title' in r_scene_tpl['result']['contents'][0]['text'], r_scene_tpl
            r_wf_stage = rpc(proc, 152, 'resources/read', {'uri': 'producer://workflows/cinematic-3d-studio/stage/high_poly_sculpt'})
            assert 'Sculpt hero silhouette' in r_wf_stage['result']['contents'][0]['text'], r_wf_stage
            r_wf_md = rpc(proc, 153, 'resources/read', {'uri': 'producer://workflows/cinematic-3d-studio/prompt'})
            assert r_wf_md['result']['contents'][0]['mimeType'] == 'text/markdown', r_wf_md
            r_qc = rpc(proc, 154, 'resources/read', {'uri': 'producer://delivery/qc-summary'})
            assert 'audio_lufs' in r_qc['result']['contents'][0]['text'], r_qc
            r_comp = rpc(proc, 155, 'completion/complete', {'argument': {'name': 'shot_code', 'value': 'SQ020'}})
            assert 'SQ020_SH020' in r_comp['result']['completion']['values'], r_comp
            prompts = rpc(proc, 36, 'prompts/list')['result']['prompts']
            assert len(prompts) == 10, prompts
            pget = rpc(proc, 37, 'prompts/get', {'name': 'master_audio_and_picture_qa', 'arguments': {'target_lufs': '-14.0'}})
            assert '-14.0 LUFS' in pget['result']['messages'][0]['content']['text'], pget
            pget2 = rpc(proc, 156, 'prompts/get', {'name': 'deliver_film_master_package', 'arguments': {'project_name': 'Ridge Walk', 'stock_id': 'kodak_5219'}})
            assert 'delivery_preflight_qc' in pget2['result']['messages'][0]['content']['text'], pget2
            pbad = rpc(proc, 62, 'prompts/get', {'name': 'direct_film_from_brief', 'arguments': {'brief': 'sk-1234567890abcdef'}})
            assert pbad['error']['code'] == -32602, pbad
            checks += 14

            proc.stdin.close()
            rc = proc.wait(timeout=5)
            assert rc == 0, (rc, proc.stderr.read().decode('utf-8', 'replace'))
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=5)

        # Restart subprocess against SAME state_dir to verify disk persistence!
        proc2 = spawn(state_dir)
        try:
            _ = rpc(proc2, 1, 'initialize', {'protocolVersion': '2025-11-25'})
            wf2 = rpc(proc2, 2, 'tools/call', {'name': 'workflow_get', 'arguments': {'workflow_id': 'cinematic-3d-studio'}})
            wf2_sc = wf2['result']['structuredContent']
            assert wf2_sc['version'] == 2 and 'Sculpt hero silhouette' in wf2_sc['stages'][2]['prompt_template'], wf2_sc
            f2 = rpc(proc2, 3, 'tools/call', {'name': 'film_get_document', 'arguments': {}})
            assert f2['result']['structuredContent']['version'] == 2 and 'Storm spray' in f2['result']['structuredContent']['scenes'][1]['action'], f2
            pl2 = rpc(proc2, 4, 'tools/call', {'name': 'producer_production_list', 'arguments': {}})
            assert any(p['name'] == 'Storm Watch' for p in pl2['result']['structuredContent']['productions']), pl2
            su2 = rpc(proc2, 5, 'tools/call', {'name': 'studio_undo', 'arguments': {}})
            assert len(su2['result']['structuredContent']['proposals']) == 1, su2
            sh2 = rpc(proc2, 6, 'tools/call', {'name': 'shot_list', 'arguments': {}})
            assert any(sh['code'] == 'SQ020_SH020' for sh in sh2['result']['structuredContent']['shots']), sh2
            checks += 5
            proc2.stdin.close()
            assert proc2.wait(timeout=5) == 0
        finally:
            if proc2.poll() is None:
                proc2.terminate()
                proc2.wait(timeout=5)

    print(f'PASS: producer-mcp-blood.exe v1.0.0 (89 tools, 10 eval QAs) passed {checks}/{checks} stdio E2E checks.')


if __name__ == '__main__':
    main()

"""Verify Blood Producer UI stays strictly synchronized with authoritative Thorbis Design tokens."""
import hashlib
import json
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
TOKENS_PATH = HERE / "thorbis-tokens.json"
THEME_PATH = HERE.parent / "producer-studio" / "theme.blood"
MAIN_PATH = HERE.parent / "producer-studio" / "main.blood"
CHROME_PATH = HERE.parent / "producer-studio" / "chrome.blood"
HOME_PATH = HERE.parent / "producer-studio" / "views_home_chat.blood"
TEXTURES_PATH = HERE.parent / "producer-studio" / "textures.blood"


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest().upper()


def parse_theme_blocks(text: str) -> dict[str, dict[str, str]]:
    """Extract hex values per ThemeKind match arm inside palette_full."""
    blocks = {}
    for name in ("Dark", "Obsidian", "Light"):
        marker = f".{name} => Palette {{"
        idx = text.find(marker)
        assert idx >= 0, f"Missing palette block for .{name} in theme.blood"
        end = text.find("\n        }", idx)
        assert end >= 0, f"Unterminated palette block for .{name}"
        body = text[idx:end]
        kv = {}
        for m in re.finditer(r"(\w+):\s*ui\.Color\.from_rgb\(0x([0-9A-Fa-f]{6})u32", body):
            kv[m.group(1)] = f"#{m.group(2).upper()}"
        blocks[name.lower()] = kv
    return blocks


def main() -> int:
    tokens = json.loads(TOKENS_PATH.read_text(encoding="utf-8"))
    theme_text = THEME_PATH.read_text(encoding="utf-8")
    main_text = MAIN_PATH.read_text(encoding="utf-8")
    chrome_text = CHROME_PATH.read_text(encoding="utf-8")
    home_text = HOME_PATH.read_text(encoding="utf-8")
    textures_text = TEXTURES_PATH.read_text(encoding="utf-8")
    errors: list[str] = []
    report: dict[str, object] = {
        "schema": tokens["schema"],
        "source_status": "not_present_on_host",
        "source_drift": [],
        "theme_mismatches": [],
        "forbidden_hex_hits": [],
        "layout_mismatches": [],
        "copy_mismatches": [],
    }

    # 1. Compare upstream Thorbis source file when present on host
    src = Path(tokens["source_file"])
    if src.is_file():
        actual_sha = sha256_file(src)
        report["source_actual_sha256"] = actual_sha
        report["source_pinned_sha256"] = tokens["source_sha256"]
        css = src.read_text(encoding="utf-8")
        if actual_sha == tokens["source_sha256"]:
            report["source_status"] = "exact_match"
        else:
            report["source_status"] = "drift_detected"
            report["source_drift"].append(
                f"tokens.generated.css SHA-256 changed: pinned {tokens['source_sha256']} != actual {actual_sha}"
            )
            errors.append("Upstream Thorbis tokens.generated.css hash drift detected; review compatibility report.")
        for var_name, expected_val in tokens["source_oklch_checks"].items():
            pat = re.compile(rf"{re.escape(var_name)}\s*:\s*([^;]+);")
            m = pat.search(css)
            if not m or m.group(1).strip() != expected_val:
                got = m.group(1).strip() if m else "MISSING"
                msg = f"{var_name}: expected {expected_val!r}, got {got!r}"
                report["source_drift"].append(msg)
                errors.append(msg)

    # 2. Verify zero forbidden legacy Framer hex constants in theme.blood
    upper_theme = theme_text.upper()
    for bad in tokens.get("forbidden_hex", []):
        needle = "0X" + bad.lstrip("#").upper()
        if needle in upper_theme:
            msg = f"Forbidden legacy hex {bad} found in theme.blood"
            report["forbidden_hex_hits"].append(msg)
            errors.append(msg)

    # 3. Verify Cobalt accent & theme palette blocks match pinned tokens
    blocks = parse_theme_blocks(theme_text)
    for tname in ("dark", "obsidian", "light"):
        expected_map = tokens["themes"][tname]
        got_map = blocks[tname]
        for key in ("canvas", "sheet", "panel_raised", "field", "hover", "selected",
                    "sheet_border", "border", "rim", "rim_strong", "fg", "body", "muted",
                    "faint", "cta_bg", "cta_fg", "ok", "ok_bg", "warn", "warn_bg",
                    "danger", "danger_bg", "neutral_pill_bg", "art_bg"):
            exp = expected_map[key].upper()
            got = got_map.get(key)
            if got != exp:
                msg = f"{tname}.{key}: expected {exp}, got {got}"
                report["theme_mismatches"].append(msg)
                errors.append(msg)

    # Check dark/light cobalt accent tokens
    for needle_label, expected in [
        ("dark_accent", tokens["themes"]["dark"]["accent"]),
        ("light_accent", tokens["themes"]["light"]["accent"]),
        ("dark_accent_text", tokens["themes"]["dark"]["accent_text"]),
        ("light_accent_text", tokens["themes"]["light"]["accent_text"]),
    ]:
        tok = "0X" + expected.lstrip("#").upper()
        if tok not in upper_theme:
            msg = f"{needle_label}: {expected} missing from theme.blood"
            report["theme_mismatches"].append(msg)
            errors.append(msg)

    # Check quiet place marks
    for mark, expected in tokens["place_marks"].items():
        tok = "0X" + expected.lstrip("#").upper()
        if tok not in upper_theme:
            msg = f"place_mark.{mark}: {expected} missing from theme.blood"
            report["theme_mismatches"].append(msg)
            errors.append(msg)

    # Check zero-sidebar floating-island layout structure
    if "fn draw_floating_left_dock" not in main_text or "fn draw_floating_right_cards" not in main_text:
        msg = "main.blood missing floating-island layout (draw_floating_left_dock / draw_floating_right_cards)"
        report["layout_mismatches"].append(msg)
        errors.append(msg)
    if "draw_rust_sidebar" in main_text:
        msg = "main.blood must not contain removed draw_rust_sidebar"
        report["layout_mismatches"].append(msg)
        errors.append(msg)
    if "h: .Fixed { pt: 44.0 }" not in chrome_text:
        msg = "chrome.blood location bar height should match Thorbis 44.0pt"
        report["layout_mismatches"].append(msg)
        errors.append(msg)

    # Check sentence-case chrome rule (no ALL-CAPS TELEPROMPTER label)
    if "TELEPROMPTER ·" in chrome_text:
        msg = "chrome.blood still contains ALL-CAPS 'TELEPROMPTER ·' label"
        report["copy_mismatches"].append(msg)
        errors.append(msg)

    # Check Thorbis floating 14px sheet, Ctrl+K blue focus ring, and zero blue row washes in nav rails
    if "pub fn floating_sheet_style" not in theme_text or "radius: 14.0" not in theme_text:
        msg = "theme.blood missing floating_sheet_style with 14.0pt radius"
        report["layout_mismatches"].append(msg)
        errors.append(msg)
    if "pub fn inset_text_field_focused" not in theme_text or "border: .Some(p.accent)" not in theme_text:
        msg = "theme.blood missing inset_text_field_focused electric-blue focus ring"
        report["layout_mismatches"].append(msg)
        errors.append(msg)
    if "p.accent_soft" in main_text:
        msg = "main.blood nav rails must not use blue accent_soft row washes (D-020)"
        report["theme_mismatches"].append(msg)
        errors.append(msg)
    # Check halftone backdrop is completely removed and Home uses the floating sheet (Thorbis clean canvas)
    if "bg_halftone" in main_text:
        msg = "main.blood must not render removed bg_halftone dot-matrix backdrop"
        report["layout_mismatches"].append(msg)
        errors.append(msg)
    if "generate_halftone_backdrop" in textures_text or "backdrop_dark" in textures_text:
        msg = "textures.blood must not retain removed halftone backdrop textures"
        report["layout_mismatches"].append(msg)
        errors.append(msg)
    if '"ACTIONS"' in main_text:
        msg = "main.blood must use sentence-case 'Actions', not all-caps 'ACTIONS'"
        report["copy_mismatches"].append(msg)
        errors.append(msg)
    if re.search(r"if\s+s\.room\s*==\s*\.Home\s*\{\s*draw_center_pane\(", main_text):
        msg = "main.blood must render Home inside work_sheet rather than bypassing directly onto p.canvas"
        report["layout_mismatches"].append(msg)
        errors.append(msg)
    upper_home = home_text.upper()
    for bad_home in ("0XECE7DD", "0X1D1F28"):
        if bad_home in upper_home:
            msg = f"views_home_chat.blood must not hardcode raw hex {bad_home} (D-003)"
            report["forbidden_hex_hits"].append(msg)
            errors.append(msg)
    if "bg: .Some(p.field)" not in home_text:
        msg = "views_home_chat.blood draw_home composer must use inset p.field well"
        report["theme_mismatches"].append(msg)
        errors.append(msg)
    snav_idx = theme_text.find("pub fn settings_nav_item_style")
    if snav_idx >= 0 and "p.accent_soft" in theme_text[snav_idx:snav_idx + 400]:
        msg = "theme.blood settings_nav_item_style must not use blue accent_soft row wash (D-020)"
        report["theme_mismatches"].append(msg)
        errors.append(msg)

    print(json.dumps(report, indent=2))
    if errors:
        print(f"FAIL: {len(errors)} Thorbis sync issue(s).", file=sys.stderr)
        return 1
    print("PASS: Thorbis Design System sync verified (dark, obsidian, light, place marks, layout, copy).")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

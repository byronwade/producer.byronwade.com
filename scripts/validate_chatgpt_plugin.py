#!/usr/bin/env python3
"""Structural preflight for Producer Studio's ChatGPT desktop plugin."""
from __future__ import annotations

import json
import re
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1] / "chatgpt-plugin"
errors: list[str] = []

def read_json(path: Path):
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except FileNotFoundError:
        errors.append(f"Missing {path.relative_to(ROOT)}")
    except (json.JSONDecodeError, UnicodeDecodeError) as exc:
        errors.append(f"Invalid {path.relative_to(ROOT)}: {exc}")
    return {}

manifest = read_json(ROOT / "plugin.json")
mcp = read_json(ROOT / "mcp.json")
if manifest:
    if manifest.get("$schema") != "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json":
        errors.append("Unexpected portable plugin schema")
    if manifest.get("name") != "producer-studio":
        errors.append("Plugin name must be producer-studio")
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", manifest.get("version", "")):
        errors.append("Version must be semantic x.y.z")
    ui = manifest.get("extensions", {}).get("com.openai", {}).get("interface", {})
    for key in ("displayName", "shortDescription", "longDescription", "developerName", "category"):
        if not isinstance(ui.get(key), str) or not ui[key].strip():
            errors.append(f"Missing interface.{key}")
    if len(ui.get("shortDescription", "")) > 30:
        errors.append("Short description exceeds 30 characters")
if mcp:
    if mcp.get("$schema") != "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json":
        errors.append("Unexpected MCP schema")
    servers = mcp.get("mcpServers")
    if not isinstance(servers, dict) or set(servers) != {"producer-studio"}:
        errors.append("mcpServers must contain exactly producer-studio")
    else:
        server = servers["producer-studio"]
        if server.get("type") != "stdio":
            errors.append("Producer MCP must use stdio")
        if server.get("command") != "${PLUGIN_ROOT}/bin/producer-mcp.exe":
            errors.append("MCP command must launch the packaged bridge")
        if server.get("args") != ["--studio"]:
            errors.append("MCP args must be exactly --studio")
        if server.get("cwd") != "${PLUGIN_ROOT}/bin":
            errors.append("MCP cwd must be the binary sibling folder")
skill = ROOT / "skills" / "producer-studio" / "SKILL.md"
if not skill.is_file():
    errors.append("Missing skills/producer-studio/SKILL.md")
else:
    body = skill.read_text(encoding="utf-8")
    match = re.match(r"^---\n([\s\S]*?)\n---\n", body)
    if not match:
        errors.append("Skill frontmatter is missing")
    else:
        front = match.group(1)
        if not re.search(r"(?m)^name:\s*producer-studio\s*$", front):
            errors.append("Skill name must be producer-studio")
        if not re.search(r"(?m)^description:\s*\S", front):
            errors.append("Skill description is required")
if errors:
    print("FAIL")
    for error in errors:
        print(f"- {error}")
    raise SystemExit(1)
print("PASS: Producer Studio plugin manifest, local MCP configuration and skill structure")
print("NOTE: Does not verify Windows executables, live pairing, runtime behavior, or OpenAI Platform approval.")

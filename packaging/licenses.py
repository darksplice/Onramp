#!/usr/bin/env python3
"""Writes the licences of everything built into Onramp. Run inside the build container, where the sources are."""
import json, pathlib, subprocess

meta = json.loads(subprocess.check_output(["cargo", "metadata", "--format-version", "1", "--locked"]))
texts = {}
for p in sorted(meta["packages"], key=lambda p: p["name"]):
    if p["name"] == "onramp":
        continue
    folder = pathlib.Path(p["manifest_path"]).parent
    found = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE"))]
    text = "\n\n".join(f.read_text(errors="replace").strip() for f in found) or f"Licence: {p['license']}. Source: {p['repository']}"
    texts.setdefault(text, []).append(f"{p['name']} {p['version']}")
for font in sorted(pathlib.Path(__file__).parent.parent.glob("ui/fonts/*-license.txt")):
    texts.setdefault(font.read_text(errors="replace").strip(), []).append(f"{font.name.removesuffix('-license.txt')} (font)")
print("Onramp includes the software below. The window toolkit, Slint, is used under its Royalty-free licence.")
for text, names in texts.items():
    print(f"\n{'=' * 78}\n{', '.join(names)}\n{'-' * 78}\n{text}")

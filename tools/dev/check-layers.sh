#!/usr/bin/env bash
#
# Enforce crate placement, naming, internal layer edges and allowed heavy dependencies.
#
#   tools/dev/check-layers.sh
#
# The layer table is in docs/ARCHITECTURE.md and the naming rules are in
# docs/decisions/repository.md. Runs as part of `task check`.

set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/../.."
[ -f Cargo.toml ] && [ -f AGENTS.md ] || { echo "${0##*/}: not at the repository root -- landed in $PWD" >&2; exit 1; }

shopt -s nullglob
manifests=(crates/*/*/Cargo.toml)
shopt -u nullglob

if [ "${#manifests[@]}" -eq 0 ]; then
  echo "check-layers: no crates yet (skipped)"
  exit 0
fi

python_bin=''
if command -v python3 >/dev/null 2>&1; then
  python_bin='python3'
elif command -v python >/dev/null 2>&1; then
  python_bin='python'
else
  echo "check-layers: python3 or python is required to inspect cargo metadata" >&2
  exit 1
fi

cargo metadata --no-deps --format-version 1 | "$python_bin" -c '
import json
import pathlib
import sys

ALLOWED_LAYERS = {
    "platform": {"platform"},
    "song": {"platform", "song"},
    "audio": {"platform", "song", "audio"},
    "screen": {"platform", "screen"},
    "web": {"platform", "web"},
    "testing": {"platform", "song", "audio", "screen", "web", "testing"},
}

FORBIDDEN_NAMES = {
    "sm-common",
    "sm-core",
    "sm-utils",
    "sm-shared",
    "sm-misc",
    "sm-helpers",
}

FORBIDDEN_TOKENS = {"karaoke", "piano", "drum", "km", "pm", "dm"}

# Heavy third-party dependencies and the layers permitted to pull them in.
# `testing` may pull any of them. `askama` is also permitted in `platform` when optional
# (for example, `sm-locale` exposing its `|t` filter behind an `askama` feature).
HEAVY_DEPS = {
    "jni": {"platform"},
    "ndk": {"platform"},
    "objc2": {"platform"},
    "cpal": {"audio"},
    "rustysynth": {"audio"},
    "midir": {"audio"},
    "ureq": {"audio", "web"},
    "sdl3": {"screen"},
    "sdl3-sys": {"screen"},
    "sdl3-ttf-sys": {"screen"},
    "qrcode": {"screen"},
    "axum": {"web"},
    "tokio": {"web"},
    "askama": {"web"},
    "tao": {"web"},
    "wry": {"web"},
    "tower": {"web"},
    "reqwest": {"web"},
}

def heavy_allowed_layers(dep_name: str):
    if dep_name in HEAVY_DEPS:
        return HEAVY_DEPS[dep_name]
    if dep_name.startswith("objc2-"):
        return {"platform"}
    return None

meta = json.load(sys.stdin)
root = pathlib.Path(meta["workspace_root"]).resolve()
errors = []

crate_layer = {}
packages = meta.get("packages", [])

for pkg in packages:
    name = pkg["name"]
    manifest = pathlib.Path(pkg["manifest_path"]).resolve()
    try:
        rel = manifest.relative_to(root)
    except ValueError:
        continue

    parts = rel.parts
    if len(parts) != 4 or parts[0] != "crates" or parts[3] != "Cargo.toml":
        errors.append(f"{name}: manifest must live at crates/<layer>/sm-<noun>/Cargo.toml (found {rel.as_posix()})")
        continue

    layer, folder = parts[1], parts[2]
    if layer not in ALLOWED_LAYERS:
        errors.append(f"{name}: unknown layer `{layer}` (expected one of {sorted(ALLOWED_LAYERS)})")
        continue

    if not name.startswith("sm-"):
        errors.append(f"{name}: crate name must start with `sm-`")
    if folder != name:
        errors.append(f"{name}: folder `{folder}` must match crate name `{name}`")
    if name in FORBIDDEN_NAMES:
        errors.append(f"{name}: grab-bag crate names are forbidden")

    tokens = set(name.split("-"))
    bad_tokens = sorted(tokens & FORBIDDEN_TOKENS)
    if bad_tokens:
        errors.append(f"{name}: product words are forbidden in crate names ({bad_tokens})")

    crate_layer[name] = layer

for pkg in packages:
    name = pkg["name"]
    layer = crate_layer.get(name)
    if layer is None:
        continue

    allowed_ours = ALLOWED_LAYERS[layer]

    for dep in pkg.get("dependencies", []):
        dep_name = dep["name"]
        kind = dep.get("kind")  # None (normal), "dev", "build"
        optional = bool(dep.get("optional", False))

        # Internal workspace crate checks
        if dep_name in crate_layer:
            dep_layer = crate_layer[dep_name]
            if dep_layer == "testing" and layer != "testing" and kind != "dev":
                errors.append(f"{name} ({layer}): `{dep_name}` is in `testing` and may only be a dev-dependency")
                continue
            if kind != "dev" and dep_layer not in allowed_ours:
                errors.append(
                    f"{name} ({layer}): may not depend on `{dep_name}` ({dep_layer}); "
                    f"allowed layers: {sorted(allowed_ours)}"
                )
            continue

        # Heavy third-party dependency checks (normal and build dependencies)
        if kind == "dev" or layer == "testing":
            continue

        allowed_for_dep = heavy_allowed_layers(dep_name)
        if allowed_for_dep is None:
            continue
        if dep_name == "askama" and layer == "platform" and optional:
            continue
        if layer not in allowed_for_dep:
            errors.append(
                f"{name} ({layer}): heavy dependency `{dep_name}` is only allowed in {sorted(allowed_for_dep)}"
            )

if errors:
    for err in errors:
        print(f"check-layers: {err}", file=sys.stderr)
    sys.exit(1)

print(f"check-layers: ok ({len(crate_layer)} crates)")
'

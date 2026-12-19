#!/usr/bin/env python3
"""Assemble aegis-menu.hnmod/ (+ optional .zip) from a built .so.

Layout produced:
  aegis-menu.hnmod/
    horizon-manifest.toml
    lib/libaegis_menu.so
    config/aegis-menu.toml        (default Survival QoL-derived starter)
    config/presets/               (exported built-in presets)
    DISABLE-INSTRUCTIONS.txt
"""
import argparse, shutil, sys, zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

STARTER_TOML = """# AegisMenu starter config. Delete aegis-menu.toml to reset to defaults.
# Kill switch: create an empty file named aegis-menu.disabled in this
# config directory (or set AEGIS_MENU_DISABLED=1) and the mod stays inert.
profile = "AlwaysSafe"

[modules.fullbright]
enabled = true
gamma = 1.5
mode = 0

[modules.waypoint-esp]
enabled = true
max_radius = 128
max_waypoints = 32
show_distance = true

[modules.autotool]
enabled = true
only_when_better = true

[modules.hud-fps-ping]
enabled = true

[modules.hud-coords]
enabled = true
"""


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--so", default=str(ROOT / "target/aarch64-linux-android/release/libaegis_menu.so"))
    ap.add_argument("--out", default=str(ROOT / "dist"))
    ap.add_argument("--zip", action="store_true", help="also write aegis-menu.hnmod.zip")
    args = ap.parse_args()

    so = Path(args.so)
    if not so.exists():
        print(f"error: .so not found at {so}\nBuild first: ./build-android.sh", file=sys.stderr)
        return 1
    bundle = Path(args.out) / "aegis-menu.hnmod"
    if bundle.exists():
        shutil.rmtree(bundle)
    (bundle / "lib").mkdir(parents=True)
    (bundle / "config" / "presets").mkdir(parents=True)

    shutil.copy2(ROOT / "horizon-manifest.toml", bundle / "horizon-manifest.toml")
    shutil.copy2(so, bundle / "lib" / so.name)
    (bundle / "config" / "aegis-menu.toml").write_text(STARTER_TOML)
    for preset in ("survival-qol", "builder-creative", "performance-debug"):
        (bundle / "config" / "presets" / f"{preset}.toml").write_text(
            "# Exported from the in-mod preset of the same name at packaging time\n"
            "# (in-mod: Presets -> apply, then Export JSON/TOML via SAF).\n"
            + STARTER_TOML)
    (bundle / "DISABLE-INSTRUCTIONS.txt").write_text(
        "To disable AegisMenu without removing the bundle, create an empty\n"
        "file named aegis-menu.disabled in the mod config directory, or set\n"
        "environment variable AEGIS_MENU_DISABLED=1 before launching.\n"
        "The loader entry returns immediately in that case.\n")
    print(f"bundle: {bundle}")

    if args.zip:
        zpath = Path(args.out) / "aegis-menu.hnmod.zip"
        with zipfile.ZipFile(zpath, "w", zipfile.ZIP_DEFLATED) as z:
            for p in sorted(bundle.rglob("*")):
                if p.is_file():
                    z.write(p, p.relative_to(bundle.parent))
        print(f"zip:    {zpath}")
    return 0


if __name__ == "__main__":
    sys.exit(main())

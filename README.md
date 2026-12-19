# AegisMenu

Native Rust `.hnmod` (`horizon-mixins`) mod menu for **Minecraft Java 26.3
(Wilderness Bound)** on **Horizon/Starling** — `arm64-v8a`, Android, Vulkan 1.3
(target: mid-range Mali-G615 MC2 class devices). No JVM, no Fabric/Forge `.jar`.

Designed strictly for **singleplayer, LAN, and mod-friendly servers**.

## Layout

```
Cargo.toml                  cdylib+rlib, LTO, panic=abort (release)
horizon-manifest.toml       bundle manifest (entry, hooks, budgets, disable flag)
src/lib.rs                  AegisRuntime: wires registry+gate+UI+hooks, C entry aegis_entry
src/module.rs               Module trait, settings schema (slider/colour/keybind/choice), WorldView/DrawSink traits
src/registry.rs             ModuleRegistry: catalog, pinning, fuzzy Navigator search
src/gate.rs                 ServerProfileGate + per-tick anti-cheat watchdog (see below)
src/config.rs               TOML-subset + JSON config, presets, atomic crash-safe saves
src/ui.rs                   Bubble / ClickGUI / HUD-editor state machine (touch+keyboard+gamepad)
src/hooks.rs                horizon-mixins adapter traits, RecorderSink, FrameBudget throttling, SAF bridge, disable flag
src/modules.rs              Fullbright, WaypointESP, AutoTool, Freecam + stub catalog (~24 more)
tests/integration.rs        mock-world end-to-end tests (gate, modules, presets, SAF)
tools/package_hnmod.py      assembles dist/aegis-menu.hnmod/ (+ optional .zip)
build-android.sh            arm64-v8a build + package
```

## Assumptions (unverifiable from here — flagged, not invented)

- The exact `.hnmod` container/manifest schema and Starling mixin anchor
  names are **our proposal** in `horizon-manifest.toml`. The crate never
  references engine offsets or private symbols: the loader adapter
  implements `WorldView`/`DrawSink`/`HorizonHooks` (`src/hooks.rs`), and
  the four mixin anchor points are named stub methods there. If Starling
  drifts, only the loader-side adapter changes.
- No real Vulkan calls are made: draws are recorded into a reused buffer
  and submitted by the adapter into Starling's command buffer.
- Catalog modules beyond the four concrete ones are registered toggles
  with final settings schemas and `is_stub() == true` — searchable,
  pinnable, gateable, but behaviour lands incrementally.

## Features

- **Floating bubble** (draggable, edge-snap, opacity/size settings) → compact
  tabbed ClickGUI sized for phones; **Navigator bar** fuzzy-searches name,
  id, category and tags; keyboard (Esc/arrows/typing) and gamepad
  (D-pad/stick, confirm, shoulder tab-cycle) drive the same state machine.
- **HUD editor**: one-tap entry, drag Feather-style widgets (FPS, Ping,
  Coords/Facing, CPS, Armor/Potion, Keystrokes, Zoom) on a 0.01 snap grid,
  clamped on-screen; layout persists in config.
- **Budgets** (Mali-G615): 256 draw calls/frame hard cap, ESP radius ≤128
  blocks / ≤64 entities, and frame-time EMA throttling that shrinks ESP
  radius under sustained >26 ms frames. Steady-state frames allocate
  nothing (sink buffer reused; verified in tests).
- **Presets**: *Survival QoL* (AlwaysSafe), *Builder/Creative* (ModFriendly),
  *Performance/Debug* (tight ESP caps). Hot-reload by re-applying a
  TOML/JSON file; invalid entries warn and keep previous values.

## Anti-cheat posture (`ServerProfileGate`)

Compliance, not evasion: nothing spoofs packets, hides execution, or
bypasses server checks (that would be both detectable and against the
spirit of the mod-friendly scope). Instead, gated modules **refuse to run**
where they aren't permitted:

| Tier | AlwaysSafe | ModFriendly | SingleplayerOnly |
|---|---|---|---|
| Cosmetic (Fullbright, HUD, own waypoints) | ✅ | ✅ | ✅ |
| QoL (AutoTool, ToggleSprint…) | ❌ | ✅ unless server vetoes | ✅ |
| ServerPermitted (Freecam, FastPlace…) | ❌ | only with explicit server consent (`Some(true)`) or SP/LAN | ✅ in SP/LAN |
| SingleplayerOnly (Fly, Speed) | ❌ | ❌ | ✅ only in SP/LAN |

- Unknown server (no declared policy) = **unconsenting** (fail closed).
- Explicit veto (`Some(false)`) while online strips everything above Cosmetic.
- **Watchdog**: the gate re-validates every tick (allocation-free probe);
  consent revoked or LAN left mid-session disables offenders within a tick.
- Every denial/forced-disable is recorded in the runtime `audit_log`.
- Master switch + **Panic Disable** (F9) flip to AlwaysSafe instantly.

## Build (host tests)

```bash
cargo test            # std-only, no crates to download
```

## Build (Android `arm64-v8a`)

Requires Rust (`rustup target add aarch64-linux-android`) and an Android NDK:

```bash
export ANDROID_NDK_HOME=$HOME/Android/Sdk/ndk/27.2.12479018   # or NDK_HOME
./build-android.sh        # cargo build --target aarch64-linux-android --release, then package
# verify what you built:
cargo check --target aarch64-linux-android   # type-check only, no NDK needed
file dist/aegis-menu.hnmod/lib/libaegis_menu.so   # expect ARM aarch64, dynamically linked
```

Output: `dist/aegis-menu.hnmod/` containing `horizon-manifest.toml`,
`lib/libaegis_menu.so`, starter `config/aegis-menu.toml`, presets, and
`DISABLE-INSTRUCTIONS.txt` (`--zip` also writes `aegis-menu.hnmod.zip`).
Install by copying the bundle where your Horizon loader expects `.hnmod`
bundles (see Assumptions — loader path is loader-specific).

## Config import/export (SAF) & crash-safe disable

- **Internal config**: `aegis-menu.toml` in the mod config dir. Saves are
  atomic (temp file + rename), so a crash/power loss mid-save keeps the
  previous config. Delete the file to reset to defaults.
- **SAF import/export**: in the ClickGUI, *Export* calls the Android-side
  `SafBridge` (`src/hooks.rs`) with display name `aegis-menu.json` (JSON)
  or `.toml`; *Import* reads the picked file and hot-applies it with the
  same schema validation (bad keys warn, never partially corrupt state).
  On device, Horizon supplies the SAF picker/dispatch; Rust only moves bytes.
- **Crash-safe disable**: create an empty file **`aegis-menu.disabled`** in
  the config dir (via SAF/file manager/adb) or set `AEGIS_MENU_DISABLED=1`.
  `aegis_entry` checks this before touching anything and returns inert.
  Remove the file to re-enable.

## Config format (supported subset)

```toml
profile = "ModFriendly"          # AlwaysSafe | ModFriendly | SingleplayerOnly
bubble_opacity = 0.85

[modules.freecam]
enabled = true
distance = 12                    # schema-clamped on apply
speed = 6.0

[hud.coords]
x = 0.01
y = 0.055
```

JSON uses the same data model (`{"profile": …, "modules": {…}, "hud": {…}}`).

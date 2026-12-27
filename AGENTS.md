# AGENTS.md - chimera-core-opencdi

Philips CD-i core for Chimera, wrapping upstream `sigsantilio/opencdi` (Rust, MIT) as a deterministic miniBox guest (`opencdi.chimeraCore`).

## Layout

- `extern/opencdi` - upstream OpenCDi pinned as a git submodule (never edit in place; every change goes in `patches/`).
- `patches/` - numbered patches applied to `extern/opencdi` by `waterbox/apply-patches.sh`.
- `waterbox/guest/` - Rust staticlib (`opencdi-guest`) implementing Chimera's C ABI over `opencdi` (`default-features = false`).
- `waterbox/native-runner/` - native reference CLI (`run-native`) linking the same `opencdi-guest` crate without miniBox.
- `waterbox/run-wbx.c` - miniBox host driver (`run-wbx`) that drives `core.wbx` with the same CLI and hashes as `run-native`.
- `waterbox/tests/gen-cdi-rom.py` - generates a 100% original 512 KiB synthetic Motorola 68000 CD-i test ROM and minimal CD-i ISO discs so all test scripts run on CI with zero copyrighted files.
- `waterbox/{waterbox.config,file_slots.json,default_keybinds.json,package-licenses.json,languages/*.json}` - package declarations and 26 language tables.

## Build and test commands

With a built Chimera checkout at `$CHIMERA` (and `MB="$CHIMERA/extern/chimera-common-minibox"` with both `build/meson-linux` and `build/meson-cpp`):

```sh
./waterbox/build-native.sh
./waterbox/build-package.sh -m "$MB" -r "$CHIMERA"
./waterbox/run-gate.sh
env -u DISPLAY ./waterbox/tests/run-frontend.sh --chimera-root "$CHIMERA"
python3 "$CHIMERA/tools/check-core-texts.py" .
"$CHIMERA/build/meson-linux/source/ui/test-packages" "$CHIMERA/build/Cores"
```

## Rules

- Keep prose plain and ASCII-only in all `.md` files.
- Never commit commercial ROMs, Philips BIOS/DVC images, or game discs.
- Never call host wall-clock APIs (`seed_rtc_from_host` / `host_local_datetime`); always seed the MK48T08 / DS1216 clock from the `rtc_start` setting.
- Keep `waterbox/guest` pure Rust with `default-features = false` (no host GUI/audio/threading crates).
- Every commit body starts with `For TASers:` and `Impact:`.

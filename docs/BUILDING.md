# Building chimera-core-opencdi

## Requirements

- Linux x86_64 host (Ubuntu 24.04 is used on CI so baseline x86-64 code generation stays portable)
- Rust nightly toolchain with `rust-src`:
  ```sh
  rustup toolchain install nightly --profile minimal -c rust-src
  ```
- GCC/G++, Python 3, Git
- A [Chimera](https://github.com/ToolAssisted-run/chimera) checkout with miniBox built for both the host (`build/meson-linux`) and C++ guest kit (`build/meson-cpp`, `-Dguest_cpp=true`), plus Chimera's engine (`chimera-run`) and package checks (`test-packages`)

## Clone

```sh
git clone --recursive https://github.com/ToolAssisted-run/chimera-core-opencdi.git
cd chimera-core-opencdi
```

## Build

```sh
export CHIMERA=/path/to/chimera
export MB="$CHIMERA/extern/chimera-common-minibox"

# 1. Native reference runner (links the same Rust crate without miniBox)
./waterbox/build-native.sh

# 2. Guest core.wbx + run-wbx + opencdi.chimeraCore package (installed into $CHIMERA/build/Cores)
./waterbox/build-package.sh -m "$MB" -r "$CHIMERA"
```

## Test scripts

```sh
# Core test script (native == sandbox, virtual clock, savestates, turbo, input, NVRAM, multi-disc swap)
./waterbox/run-gate.sh

# Language key consistency check
python3 "$CHIMERA/tools/check-core-texts.py" .

# Chimera package contract tests
"$CHIMERA/build/meson-linux/source/ui/test-packages" "$CHIMERA/build/Cores"

# Frontend test script through chimera-run (--check-turbo-states, movie columns, clock setting)
env -u DISPLAY ./waterbox/tests/run-frontend.sh --chimera-root "$CHIMERA"
```

## Continuous integration

`.github/workflows/chimera.yml` runs on Ubuntu 24.04 for every push, pull request, manual dispatch, and daily nightly schedule. It builds Chimera, miniBox, the native reference, and `opencdi.chimeraCore`, runs all four checks above using the synthetic 68000 CD-i test ROM, and publishes a nightly release on schedule or manual dispatch.

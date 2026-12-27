#!/bin/bash
# Builds core.wbx (OpenCDi for miniBox) and build/wbx/run-wbx (host driver).
# Usage: ./build-guest.sh -m <miniBox dir> [-j N]
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
minibox="${MINIBOX_DIR:-}"
jobs="$(nproc)"
while getopts "m:j:" opt; do
	case "$opt" in
		m) minibox="$OPTARG" ;;
		j) jobs="$OPTARG" ;;
		*) exit 2 ;;
	esac
done
[ -n "$minibox" ] || { echo "build-guest.sh: pass -m <miniBox dir> or set MINIBOX_DIR" >&2; exit 1; }
minibox="$(cd "$minibox" && pwd)"
mbc="$minibox/build/meson-cpp"
sr="$mbc/guest-sysroot"
[ -f "$sr/lib/libstdc++.a" ] || { echo "miniBox C++ guest kit missing at $sr" >&2; exit 1; }
gccver="$(basename "$(ls -d "$sr"/include/c++/* | head -1)")"

sh "$here/apply-patches.sh"

export CARGO_TARGET_DIR="$root/build/guest"
( cd "$here/guest" && cargo +nightly build --release -j "$jobs" )
lib="$root/build/guest/waterbox-guest/release/libopencdi_guest.a"

mblinux="$minibox/build/meson-linux"
[ -x "$mblinux/musl-gcc" ] || { echo "miniBox guest kit missing at $mblinux (musl-gcc)" >&2; exit 1; }

out="$root/build/wbx"
mkdir -p "$out"
"$mblinux/musl-gcc" -c -x c++ -std=gnu++17 -mcmodel=large -fno-pic -fno-pie -fno-stack-protector \
	-fcf-protection=none -fno-exceptions -fno-rtti -O2 -nostdinc++ -I"$sr/include/c++/$gccver" \
	-I"$sr/include/c++/$gccver/x86_64-linux-musl" -I"$minibox/source/guest/include" -I"$minibox/extern/emulibc" \
	-o "$out/guest-syscalls.o" "$here/guest-syscalls.cpp"
"$mblinux/musl-gcc" -c -mcmodel=large -fno-pic -fno-pie -fno-stack-protector -fcf-protection=none \
	-O2 -o "$out/libgcc-builtins.o" "$here/guest/libgcc-builtins.c"
"$mblinux/musl-gcc" -c -mcmodel=large -fno-pic -fno-pie -fno-stack-protector -fcf-protection=none \
	-O2 -o "$out/unwind-stubs.o" "$here/guest/unwind-stubs.c"

exports=""
for e in Init GetLoadError IsButtonActive IsAxisActive SetButton SetAxis SetRenderingEnabled \
	FrameAdvance IsRunning InputWasRead GetFrameCount GetExecutedTicks GetMachineTimeNs \
	GetVideoBgra GetVideoWidth GetVideoHeight GetVsyncNumerator GetVsyncDenominator \
	GetAudio GetAudioSampleCount \
	GetSaveDataFileCount GetSaveDataFileName GetSaveDataFileSize GetSaveDataFileBuffer \
	GetMemoryDomainCount GetMemoryDomainName GetMemoryDomainPtr GetMemoryDomainSize GetMemoryDomainWritable \
	GetDriveCount GetDriveName GetDriveLight GetDriveMediaCount GetDriveMediaName GetDriveMediaSelected GetDriveMediaInserted \
	GetRegisterCount GetRegisterName GetRegisterValue GetBoardKind \
	WindowRequest WindowRequestBuffer; do
	exports="$exports -Wl,-u,$e"
done

"$mblinux/musl-gcc" -mcmodel=large -fno-pic -fno-pie -fno-stack-protector -fcf-protection=none \
	-static -no-pie -Wl,--eh-frame-hdr,-O2,--no-relax,-z,stack-size=8388608 \
	-T "$minibox/source/guest/linkscript.T" $exports \
	-Wl,-u,pthread_mutexattr_init -Wl,-u,pthread_mutexattr_settype \
	-Wl,-u,pthread_mutexattr_destroy -Wl,-u,pthread_once -Wl,-u,pthread_key_create \
	-Wl,-u,pthread_cond_wait -Wl,-u,pthread_cond_broadcast \
	-o "$out/core.wbx" \
	"$mbc/source/guest/cxxglue.c.o" "$mbc/source/guest/emulibc.c.o" \
	"$out/guest-syscalls.o" "$out/libgcc-builtins.o" "$out/unwind-stubs.o" \
	"$lib" \
	-L"$sr/lib" -lstdc++ -lm

python3 "$minibox/source/guest/wbx-tp-rewrite.py" "$out/core.wbx"
sh "$minibox/source/guest/check-wbx.sh" "$out/core.wbx"
echo "built: $out/core.wbx"

[ -f "$mblinux/source/host/libminiboxhost.so" ] || mblinux="$mbc"
gcc -O2 -Wall -I"$minibox/source/host" -o "$out/run-wbx" "$here/run-wbx.c" \
	"$mblinux/source/host/libminiboxhost.so" -Wl,-rpath,"$mblinux/source/host" -ldl
echo "built: $out/run-wbx"

#!/bin/bash
# Frontend test script for OpenCDi: drives the packaged opencdi.chimeraCore
# through Chimera's real chimera-run and headless Chimera window on the
# synthetic 68000 CD-i test ROM.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
chimera_root="${CHIMERA_ROOT:-}"
while [ $# -gt 0 ]; do
	case "$1" in
		--chimera-root) chimera_root="$2"; shift 2 ;;
		*) shift ;;
	esac
done
[ -n "$chimera_root" ] || for c in "$root/chimera-checkout" "$root/../chimera" "$HOME/chimera"; do
	[ -x "$c/build/meson-linux/chimera-run" ] && { chimera_root="$c"; break; }
done
[ -n "$chimera_root" ] || { echo "chimera checkout not found; pass --chimera-root <path>" >&2; exit 1; }
chimera_root="$(cd "$chimera_root" && pwd)"

crun="$chimera_root/build/meson-linux/chimera-run"
pkg="$chimera_root/build/Cores/opencdi.chimeraCore"
native="$root/build/native/release/run-native"
gen="$here/gen-cdi-rom.py"

[ -x "$crun" ] || { echo "missing $crun" >&2; exit 1; }
[ -f "$pkg" ] || { echo "missing $pkg - run waterbox/build-package.sh" >&2; exit 1; }
[ -x "$native" ] || { echo "missing $native - run waterbox/build-native.sh" >&2; exit 1; }

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

ok=0; failed=0; skipped=0
report() {
	printf "%-24s %-6s %s\n" "$1" "$2" "$3"
	case "$2" in
		PASS) ok=$((ok + 1)) ;;
		FAIL) failed=$((failed + 1)) ;;
		SKIP) skipped=$((skipped + 1)) ;;
	esac
}

printf "%-24s %-6s %s\n" "Check" "Result" "Detail"
printf "%-24s %-6s %s\n" "-----" "------" "------"

python3 "$gen" --rom "$work/test.rom" --disc "$work/disc1.iso" --label "CHIMERA_DISC_1"
printf '[Input]\nLogKey:#\n' > "$work/empty.txt"

# 1. Boot through chimera-run matches native reference Plane A RAM
proj="$work/game.chimeraProject"
"$crun" --new-project "$proj" "$pkg" "$work/disc1.iso" "$work/empty.txt" \
	--settings '{"bios":"custom","region":"pal","rtc_start":788918400}' \
	--firmware "bios.rom=$work/test.rom" >/dev/null 2>&1
"$crun" --project "$proj" "$pkg" --files "$work" \
	--firmware "bios.rom=$work/test.rom" \
	--frames 20 --dump "Plane A RAM=$work/pa_fe.bin" \
	--record "$work/rec.txt" >/dev/null 2>&1

nd="$work/nat"
mkdir -p "$nd"
cp "$work/test.rom" "$nd/bios.rom"
cp "$work/disc1.iso" "$nd/disc1.iso"
printf '{"cd":["disc1.iso"]}' > "$nd/slots"
printf '{"bios":"custom","region":"pal","rtc_start":788918400}' > "$nd/settings"
"$native" "$nd" --frames 20 --dump-domain "Plane A RAM" "$work/pa_nat.bin" >/dev/null 2>&1

if [ -s "$work/pa_fe.bin" ] && cmp -s "$work/pa_fe.bin" "$work/pa_nat.bin"; then
	report "project:equivalence" PASS "20 frames through chimera-run, Plane A RAM identical to native reference"
else
	report "project:equivalence" FAIL "Plane A RAM differs between chimera-run and native reference"
fi

# 2. Turbo states check (--check-turbo-states)
proj_turbo="$work/turbo.chimeraProject"
"$crun" --new-project "$proj_turbo" "$pkg" "$work/disc1.iso" "$work/rec.txt" \
	--settings '{"bios":"custom","region":"pal","rtc_start":788918400}' \
	--firmware "bios.rom=$work/test.rom" >/dev/null 2>&1
if "$crun" --project "$proj_turbo" "$pkg" --files "$work" \
	--firmware "bios.rom=$work/test.rom" \
	--check-turbo-states 10,20 >"$work/turbo.log" 2>&1; then
	report "turbo:states" PASS "states at frames 10 and 20 are identical drawn or undrawn"
else
	report "turbo:states" FAIL "$(tail -n 3 "$work/turbo.log" | tr '\n' ' ')"
fi

# 3. Movie columns match controller setting (gamepad vs pointer)
proj_ptr="$work/ptr.chimeraProject"
"$crun" --new-project "$proj_ptr" "$pkg" "$work/disc1.iso" "$work/empty.txt" \
	--settings '{"bios":"custom","region":"pal","controller":"pointer"}' \
	--firmware "bios.rom=$work/test.rom" >/dev/null 2>&1
"$crun" --project "$proj_ptr" "$pkg" --files "$work" \
	--firmware "bios.rom=$work/test.rom" \
	--frames 1 --record "$work/rec_ptr.txt" >/dev/null 2>&1
gline="$(grep '^|' "$work/rec.txt" | head -1)"
pline="$(grep '^|' "$work/rec_ptr.txt" | head -1)"
if [ "$gline" = "|.|........|" ] && [ "$pline" = "|.|32768,32768,...|" ]; then
	report "controller:columns" PASS "gamepad=[$gline] pointer=[$pline]"
else
	report "controller:columns" FAIL "gamepad=[$gline] pointer=[$pline]"
fi

# 4. Settings: rtc_start changes guest RAM through chimera-run
proj2="$work/rtc.chimeraProject"
"$crun" --new-project "$proj2" "$pkg" "$work/disc1.iso" "$work/empty.txt" \
	--settings '{"bios":"custom","region":"pal","rtc_start":946684800}' \
	--firmware "bios.rom=$work/test.rom" >/dev/null 2>&1
"$crun" --project "$proj2" "$pkg" --files "$work" \
	--firmware "bios.rom=$work/test.rom" \
	--frames 10 --dump "Plane A RAM=$work/pa_rtc.bin" >/dev/null 2>&1
if [ -s "$work/pa_rtc.bin" ] && ! cmp -s "$work/pa_fe.bin" "$work/pa_rtc.bin"; then
	report "settings:clock" PASS "rtc_start reaches the emulated MK48T08 clock through Chimera"
else
	report "settings:clock" FAIL "changing rtc_start did not change Plane A RAM"
fi

echo
echo "$ok ok, $failed failed, $skipped skipped"
[ "$failed" -eq 0 ]

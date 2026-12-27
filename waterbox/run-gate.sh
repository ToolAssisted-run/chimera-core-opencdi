#!/bin/bash
# Core test script for OpenCDi: proves native == sandbox equivalence, virtual
# time, savestate round-trip (--rerecord and cross-process session), turbo
# invariance, input polling/lag frames, pointer mode, NVRAM save round-trip,
# multi-disc swap, and BIOS refusal when missing.
#
# Uses a 100% original synthetic 68000 CD-i test ROM (tests/gen-cdi-rom.py), so
# every check runs on CI with zero copyrighted Philips BIOS or game discs.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"

native="$root/build/native/release/run-native"
wbx="$root/build/wbx/run-wbx"
core="$root/build/wbx/core.wbx"
gen="$here/tests/gen-cdi-rom.py"

[ -x "$native" ] || { echo "missing $native - run waterbox/build-native.sh" >&2; exit 1; }
[ -x "$wbx" ] && [ -f "$core" ] || { echo "missing $wbx / $core - run waterbox/build-guest.sh" >&2; exit 1; }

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

# Generate synthetic test ROM and two minimal CD-i discs
python3 "$gen" --rom "$work/test.rom" --disc "$work/disc1.iso" --label "CHIMERA_DISC_1"
python3 "$gen" --disc "$work/disc2.iso" --label "CHIMERA_DISC_2"

# 1. Refuses cleanly when no BIOS is provided
d="$work/nobios"
mkdir -p "$d"
printf '{"bios":"custom"}' > "$d/settings"
n_err="$("$native" "$d" --frames 1 2>&1 || true)"
w_err="$("$wbx" "$core" "$d" --frames 1 2>&1 || true)"
if printf '%s' "$n_err" | grep -q 'error.no_bios' && printf '%s' "$w_err" | grep -q 'error.no_bios'; then
	report "nobios:refuses" PASS "both native and sandbox refuse cleanly without bios.rom"
else
	report "nobios:refuses" FAIL "native=[$n_err] wbx=[$w_err]"
fi

# 2. Boot & equivalence (native == sandbox across RAM domains, video, audio, ticks)
d="$work/boot"
mkdir -p "$d"
cp "$work/test.rom" "$d/bios.rom"
printf '{"bios":"custom","region":"pal","rtc_start":788918400}' > "$d/settings"
n_out="$("$native" "$d" --frames 20 --dump-domain "Plane A RAM" "$work/pa_n.bin")"
w_out="$("$wbx" "$core" "$d" --frames 20 --dump-domain "Plane A RAM" "$work/pa_w.bin")"
w_out_early="$("$wbx" "$core" "$d" --frames 10)"
if [ "$n_out" = "$w_out" ] && [ "$w_out" != "$w_out_early" ] && cmp -s "$work/pa_n.bin" "$work/pa_w.bin"; then
	fc="$(python3 -c 'import struct,sys; print(struct.unpack_from(">I", open(sys.argv[1],"rb").read(), 0x110)[0])' "$work/pa_w.bin")"
	if [ "$fc" -ge 18 ]; then
		report "boot:equivalence" PASS "20 frames, native == sandbox ($fc VBLANK ticks executed)"
	else
		report "boot:equivalence" FAIL "CPU did not execute frame loop (frame counter=$fc)"
	fi
else
	report "boot:equivalence" FAIL "native=[$n_out] wbx=[$w_out]"
fi

# 3. Video drew non-black changing frames
v10="$(printf '%s' "$w_out_early" | sed -n 's/.*video=\([0-9a-f]*\).*/\1/p')"
v20="$(printf '%s' "$w_out" | sed -n 's/.*video=\([0-9a-f]*\).*/\1/p')"
if [ -n "$v10" ] && [ -n "$v20" ] && [ "$v10" != "$v20" ]; then
	report "video:drew" PASS "MCD-212 drew changing frames (10f=$v10, 20f=$v20), native == sandbox"
else
	report "video:drew" FAIL "video hashes did not advance (10f=$v10, 20f=$v20)"
fi

# 4. Virtual time: host stall changes nothing; rtc_start setting reaches guest RTC
w_stall="$("$wbx" "$core" "$d" --frames 20 --stall-ms 250)"
d_rtc="$work/boot_rtc"
mkdir -p "$d_rtc"
cp "$work/test.rom" "$d_rtc/bios.rom"
printf '{"bios":"custom","region":"pal","rtc_start":946684800}' > "$d_rtc/settings"
w_rtc="$("$wbx" "$core" "$d_rtc" --frames 10 --dump-domain "Plane A RAM" "$work/pa_rtc.bin")"
n_rtc="$("$native" "$d_rtc" --frames 10)"
rtc_1995="$(python3 -c 'import sys; print(open(sys.argv[1],"rb").read()[0x100:0x108].hex())' "$work/pa_w.bin")"
rtc_2000="$(python3 -c 'import sys; print(open(sys.argv[1],"rb").read()[0x100:0x108].hex())' "$work/pa_rtc.bin")"
if [ "$w_stall" = "$w_out" ] && [ "$w_rtc" = "$n_rtc" ] && [ "$rtc_1995" != "$rtc_2000" ] && [ "${rtc_2000:14:2}" = "00" ] && [ "${rtc_1995:14:2}" = "95" ]; then
	report "time:virtual" PASS "250 ms host stall changed nothing; rtc_start reaches MK48T08 ($rtc_1995 vs $rtc_2000)"
else
	report "time:virtual" FAIL "stall_eq=$([ "$w_stall" = "$w_out" ] && echo yes || echo no) rtc95=$rtc_1995 rtc00=$rtc_2000"
fi

# 5. Savestate rerecord (save+load every frame) and cross-process session
w_rerec="$("$wbx" "$core" "$d" --frames 20 --rerecord)"
"$wbx" "$core" "$d" --frames 10 --save-state 10 "$work/mid.state" >/dev/null
w_sess="$("$wbx" "$core" "$d" --frames 20 --load-state "$work/mid.state")"
# Compare ticks, time_ns, and all RAM domains between straight run and session resume
dom_straight="$(printf '%s' "$w_out" | sed 's/.*ticks=/ticks=/; s/ polled=[0-9]*//; s/ video=.*domains=/ domains=/')"
dom_sess="$(printf '%s' "$w_sess" | sed 's/.*ticks=/ticks=/; s/ polled=[0-9]*//; s/ video=.*domains=/ domains=/')"
sess_polled="$(printf '%s' "$w_sess" | sed -n 's/.*polled=\([0-9]*\).*/\1/p')"
if [ "$w_rerec" = "$w_out" ] && [ "$dom_sess" = "$dom_straight" ] && [ "$sess_polled" = "10" ]; then
	report "state:roundtrip" PASS "per-frame rerecord and cross-process session resume match straight run"
else
	report "state:roundtrip" FAIL "rerec_eq=$([ "$w_rerec" = "$w_out" ] && echo yes || echo no) sess=[$dom_sess] want=[$dom_straight]"
fi

# 6. Turbo invariance (SetRenderingEnabled toggling changes nothing)
w_turbo="$("$wbx" "$core" "$d" --frames 20 --turbo-every 3)"
if [ "$w_turbo" = "$w_out" ]; then
	report "turbo:invariant" PASS "undrawn frames leave RAM, ticks, video and audio identical"
else
	report "turbo:invariant" FAIL "turbo=[$w_turbo] want=[$w_out]"
fi

# 7. Input: gamepad button + D-pad reaches Slave MCU channel 0, and lag/polled count works
n_in="$("$native" "$d" --frames 20 --press 4:4:8 --press 6:4:7 --dump-domain "Plane A RAM" "$work/pa_in_n.bin")"
w_in="$("$wbx" "$core" "$d" --frames 20 --press 4:4:8 --press 6:4:7 --dump-domain "Plane A RAM" "$work/pa_in_w.bin")"
pkt_cnt="$(python3 -c 'import struct,sys; print(struct.unpack_from(">I", open(sys.argv[1],"rb").read(), 0x118)[0])' "$work/pa_in_w.bin")"
pkt_idle="$(python3 -c 'import struct,sys; print(struct.unpack_from(">I", open(sys.argv[1],"rb").read(), 0x118)[0])' "$work/pa_w.bin")"
polled="$(printf '%s' "$w_in" | sed -n 's/.*polled=\([0-9]*\).*/\1/p')"
if [ "$n_in" = "$w_in" ] && [ "$w_in" != "$w_out" ] && [ "$pkt_cnt" -gt "$pkt_idle" ] && [ "$polled" -ge 18 ]; then
	report "input:gamepad" PASS "buttons/dpad reached Slave Ch0 ($pkt_cnt packets, $polled polled frames), native == sandbox"
else
	report "input:gamepad" FAIL "eq=$([ "$n_in" = "$w_in" ] && echo yes || echo no) pkt=$pkt_cnt idle=$pkt_idle polled=$polled"
fi

# 8. Input: pointer mode (absolute Pointer X/Y axes + Button 1)
d_ptr="$work/ptr"
mkdir -p "$d_ptr"
cp "$work/test.rom" "$d_ptr/bios.rom"
printf '{"bios":"custom","region":"pal","controller":"pointer"}' > "$d_ptr/settings"
n_ptr="$("$native" "$d_ptr" --frames 12 --axis 3:0:49152 --axis 3:1:16384 --press 3:3:8 --dump-domain "Plane A RAM" "$work/pa_ptr_n.bin")"
w_ptr="$("$wbx" "$core" "$d_ptr" --frames 12 --axis 3:0:49152 --axis 3:1:16384 --press 3:3:8 --dump-domain "Plane A RAM" "$work/pa_ptr_w.bin")"
ptr_pkt="$(python3 -c 'import sys; print(open(sys.argv[1],"rb").read()[0x114:0x118].hex())' "$work/pa_ptr_w.bin")"
if [ "$n_ptr" = "$w_ptr" ] && [ "$ptr_pkt" != "00000000" ]; then
	report "input:pointer" PASS "absolute Pointer X/Y + Button 1 reached Slave Ch0 (pkt=$ptr_pkt), native == sandbox"
else
	report "input:pointer" FAIL "eq=$([ "$n_ptr" = "$w_ptr" ] && echo yes || echo no) pkt=$ptr_pkt"
fi

# 9. NVRAM save data round-trip (mounted nvram.bin read by CPU, CPU writes exported back)
d_nv="$work/nvram"
mkdir -p "$d_nv" "$work/nv_exp_n" "$work/nv_exp_w"
cp "$work/test.rom" "$d_nv/bios.rom"
python3 -c 'd=bytearray(8192); d[0:4]=b"\x12\x34\x56\x78"; open("'"$d_nv/nvram.bin"'","wb").write(d)'
printf '{"savedata":["nvram.bin"]}' > "$d_nv/slots"
printf '{"bios":"custom","region":"pal"}' > "$d_nv/settings"
n_nv="$("$native" "$d_nv" --frames 6 --dump-domain "Plane A RAM" "$work/pa_nv_n.bin" --export-save "$work/nv_exp_n")"
w_nv="$("$wbx" "$core" "$d_nv" --frames 6 --dump-domain "Plane A RAM" "$work/pa_nv_w.bin" --export-save "$work/nv_exp_w")"
read_back="$(python3 -c 'import sys; print(open(sys.argv[1],"rb").read()[0x108:0x10C].hex())' "$work/pa_nv_w.bin")"
exported="$(python3 -c 'import sys; b=open(sys.argv[1],"rb").read(); print(len(b), b[0:8].hex())' "$work/nv_exp_w/nvram.bin")"
if [ "$n_nv" = "$w_nv" ] && cmp -s "$work/nv_exp_n/nvram.bin" "$work/nv_exp_w/nvram.bin" && [ "$read_back" = "12345678" ] && [ "$exported" = "8192 12345678c0de5aa5" ]; then
	report "savedata:nvram" PASS "mounted NVRAM reached CPU (12345678) and CPU writes exported (8192 B, c0de5aa5), native == sandbox"
else
	report "savedata:nvram" FAIL "read=[$read_back] exported=[$exported]"
fi

# 10. Multi-disc swap (Disc Swap hold opens tray, Next Disc selects disc 2, release inserts disc 2)
d_cd="$work/multidisc"
mkdir -p "$d_cd"
cp "$work/test.rom" "$d_cd/bios.rom"
cp "$work/disc1.iso" "$d_cd/disc1.iso"
cp "$work/disc2.iso" "$d_cd/disc2.iso"
printf '{"cd":["disc1.iso","disc2.iso"]}' > "$d_cd/slots"
printf '{"bios":"custom","region":"pal"}' > "$d_cd/settings"
n_cd="$("$native" "$d_cd" --frames 15 --press 4:3:3 --press 5:1:2 --dump-domain "Plane A RAM" "$work/pa_cd_n.bin")"
w_cd="$("$wbx" "$core" "$d_cd" --frames 15 --press 4:3:3 --press 5:1:2 --dump-domain "Plane A RAM" "$work/pa_cd_w.bin")"
w_cd_rr="$("$wbx" "$core" "$d_cd" --frames 15 --rerecord --press 4:3:3 --press 5:1:2)"
disc_events="$(python3 -c 'import struct,sys; print(struct.unpack_from(">I", open(sys.argv[1],"rb").read(), 0x120)[0])' "$work/pa_cd_w.bin")"
if [ "$n_cd" = "$w_cd" ] && [ "$w_cd_rr" = "$w_cd" ] && [ "$disc_events" -ge 3 ]; then
	report "disc:swap" PASS "tray open, disc 2 select, close ($disc_events Slave Ch3 status events) + rerecord: native == sandbox"
else
	report "disc:swap" FAIL "eq=$([ "$n_cd" = "$w_cd" ] && echo yes || echo no) rr=$([ "$w_cd_rr" = "$w_cd" ] && echo yes || echo no) events=$disc_events"
fi

echo
echo "$ok ok, $failed failed, $skipped skipped"
[ "$failed" -eq 0 ]

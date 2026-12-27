#!/bin/sh
# Applies patches/*.patch to extern/opencdi, idempotently.
set -eu
here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/.." && pwd)"
sub="$root/extern/opencdi"

patches="$(find "$root/patches" -maxdepth 1 -name '*.patch' | sort)"
[ -n "$patches" ] || { echo "no patches"; exit 0; }

all_applied=1
for p in $patches; do
	if ! git -C "$sub" apply --reverse --check "$p" 2>/dev/null; then
		all_applied=0
		break
	fi
done
if [ "$all_applied" = 1 ]; then
	n="$(printf '%s\n' "$patches" | wc -l | tr -d ' ')"
	echo "already applied: all $n patches"
	exit 0
fi

for p in $patches; do
	if git -C "$sub" apply --reverse --check "$p" 2>/dev/null; then
		echo "already applied: $(basename "$p")"
	elif git -C "$sub" apply --check "$p" 2>/dev/null; then
		git -C "$sub" apply "$p"
		echo "applied: $(basename "$p")"
	else
		echo "error: cannot apply $(basename "$p") cleanly to $sub" >&2
		exit 1
	fi
done

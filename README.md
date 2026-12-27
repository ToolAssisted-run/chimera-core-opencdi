# OpenCDi core for Chimera

A Philips CD-i emulator core for [Chimera](https://github.com/ToolAssisted-run/chimera), built on [OpenCDi](https://github.com/sigsantilio/opencdi) (MIT).

## What it runs

- Philips CD-i (Mono-I boards: Philips CD-i 220 F2 and Magnavox CD-i 200)
- Experimental Mono-IV support (Philips CD-i 490)
- Digital Video Cartridge (VMPEG on Mono-I, IMPEG on Mono-IV)
- Multi-disc titles (`.chd`, `.cue`, `.iso`, `.bin`) with live disc swapping
- Battery-backed NVRAM save data export and import (`nvram.bin`)

## Installation

1. Download `opencdi.chimeraCore` from the [Releases](https://github.com/ToolAssisted-run/chimera-core-opencdi/releases) page.
2. Place `opencdi.chimeraCore` into Chimera's `Cores` folder.
3. Supply your own Philips CD-i system BIOS ROM (such as `cdi220b.rom`, `cdi200.rom`, or `cdi490a.rom`) and, for Digital Video titles, the Digital Video Cartridge ROM (`vmpega.rom` or `impega.rom`) in Chimera's Firmware Manager.

No copyrighted Philips BIOS, DVC ROM, or game disc is included in this repository or its releases.

## Building and testing

See [docs/BUILDING.md](docs/BUILDING.md) for build requirements and test scripts, and [docs/PLAN.md](docs/PLAN.md) for design notes and measurements.

## Licence

The integration and patches in this repository are MIT-licensed (see [LICENSE](LICENSE)). Upstream [OpenCDi](https://github.com/sigsantilio/opencdi) is MIT-licensed.

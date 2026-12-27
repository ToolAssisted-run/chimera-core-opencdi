# Plan and Design Log - chimera-core-opencdi

## Feasibility (2026-12-27, Chimera issue #887)

- **Upstream:** `sigsantilio/opencdi` pinned at `v0.4.6` (`48f4b74eb68417b203fef7582097a727e84445b1`).
- **Licence:** MIT (with MIT / Apache-2.0 / BSD-3-Clause / Zlib pure-Rust crates). Allows modification and binary distribution without restrictions.
- **Single-threaded and deterministic:** With `default-features = false`, OpenCDi disables `winit`, `softbuffer`, `cpal`, `gilrs`, and all OS threading. Emulation is strictly single-threaded, scanline-driven (`Machine::run_frame()`), with pure-Rust `m68k`, `chd`, `flate2/zlib-rs`, and `oxideav-mp2`.
- **Clock:** Upstream exposes `nvram::civil_from_unix_secs` and `set_clock` on both the Mono-I MK48T08 and Mono-IV DS1216 clocks. The Chimera adapter seeds the clock from the `rtc_start` setting and never reads the host wall clock (`seed_rtc_from_host` is never called).
- **Picture and sound:** MCD-212 renders directly into a 768x560 XRGB8888/BGRA framebuffer in guest RAM (no GPU or Mesa needed). Audio is mixed to 44,100 Hz stereo via a deterministic rational polyphase resampler using plain `f32` arithmetic.
- **What the user supplies:** A Philips CD-i system BIOS ROM (`cdi220b.rom`, `cdi200.rom`, `cdi490a.rom`, or a custom 512 KiB ROM) and optionally a Digital Video Cartridge ROM (`vmpega.rom` or `impega.rom`) when `dvc` is turned on.
- **Public CI test coverage:** `waterbox/tests/gen-cdi-rom.py` builds a 100% original 512 KiB synthetic Motorola 68000 CD-i test ROM and minimal CD-i ISO images that exercise the CPU, MCD-212 ICA display output, MK48T08 RTC, NVRAM read/write, Slave MCU channel 0 input polling, and Slave MCU channel 3 disc-swap status packets. Commercial Philips BIOSes and commercial game discs were not tested on CI.

## Decisions

### 2026-12-27: Initial port (owner-approved, Chimera issue #887)

- **Controller modes (`gamepad` vs `pointer`):** All CD-i input devices drive the Slave MCU pointer and two buttons (`Button 1`, `Button 2`, plus combined `Button 1+2`). Declaring a `controller` setting (`gamepad` or `pointer`) hides unused columns via `IsButtonActive` / `IsAxisActive`: `gamepad` shows the 8-button D-pad + 3-level Speed switch, while `pointer` exposes absolute `Pointer X` / `Pointer Y` (0..65535) axes plus the three click buttons.
- **Patch 0001 (`patches/0001-chimera-hooks.patch`):** Minimal upstream hook adding `input_polled` flags on `SlaveHle` channel 0 and Mono-IV `Ikat` port B reads (for Chimera's lag-frame counter `InputWasRead`), `CdiBus::eject_cdrom()` for live multi-disc tray open/close, and `CdiBus::set_rtc_datetime()` for unified deterministic RTC seeding.
- **Turbo safety:** MCD-212 `render_line` executes ICA/DCA display control instructions and raises hardware interrupts, so it always runs during `FrameAdvance`, ensuring `--check-turbo-states` produces bit-identical savestates whether drawing is enabled or disabled.
- **Memory domains and windows:** Exposes `Plane A RAM` (512 KiB), `Plane B RAM` (512 KiB), `System RAM` (512 KiB), `NVRAM` (8 KiB Mono-I / 32 KiB Mono-IV), and `CDIC RAM` (15 KiB), plus `GetSaveDataFile*` (`nvram.bin`), `GetDrive*` (CD-i optical drive), and `GetRegister*` (68000 D0-D7, A0-A7, PC, SR) so miniBox's ready-made Save Data and Registers windows are included automatically.

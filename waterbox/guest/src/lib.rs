//! OpenCDi core for Chimera (Philips CD-i, Mono-I and experimental Mono-IV).
//!
//! Built twice from the same source:
//!   - as a staticlib linked into `core.wbx` for the miniBox sandbox, and
//!   - as an rlib linked into `run-native` for the native reference driver.

#![allow(non_snake_case)]
#![allow(clippy::missing_safety_doc)]

use opencdi::audio;
use opencdi::bios;
use opencdi::bus::BoardKind;
use opencdi::deinterlace::Deinterlacer;
use opencdi::input_script::{BTN_1, BTN_2, BTN_3, MAX_X, MAX_Y, PadSpeed, START_X, START_Y};
use opencdi::machine::Machine;
use opencdi::mcd212::{self, SCREEN_HEIGHT, SCREEN_WIDTH, VideoMode};
use opencdi::nvram::civil_from_unix_secs;
use serde_json::Value;
use std::ffi::CString;
use std::path::Path;

// ---- Controller wire layout (matches waterbox.config) -----------------------

pub const BTN_RESET: u32 = 0;
pub const BTN_PREV_DISC: u32 = 1;
pub const BTN_NEXT_DISC: u32 = 2;
pub const BTN_DISC_SWAP: u32 = 3;
pub const BTN_UP: u32 = 4;
pub const BTN_DOWN: u32 = 5;
pub const BTN_LEFT: u32 = 6;
pub const BTN_RIGHT: u32 = 7;
pub const BTN_1_WIRE: u32 = 8;
pub const BTN_2_WIRE: u32 = 9;
pub const BTN_3_WIRE: u32 = 10;
pub const BTN_SPEED: u32 = 11;
pub const NUM_BUTTONS: i32 = 12;

pub const AXIS_PTR_X: usize = 0;
pub const AXIS_PTR_Y: usize = 1;
pub const NUM_AXES: i32 = 2;

const MAX_AUDIO_PAIRS: usize = 2048;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ControllerMode {
    Gamepad,
    Pointer,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RegionSetting {
    Auto,
    Pal,
    Ntsc,
}

pub struct Settings {
    pub bios: String,
    pub dvc: bool,
    pub region: RegionSetting,
    pub controller: ControllerMode,
    pub studio_levels: bool,
    pub deinterlace: bool,
    pub rtc_start: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            bios: "cdi220b".to_string(),
            dvc: false,
            region: RegionSetting::Auto,
            controller: ControllerMode::Gamepad,
            studio_levels: false,
            deinterlace: false,
            rtc_start: 788_918_400, // 1995-01-01 00:00:00 UTC
        }
    }
}

fn say(key: &str, args: &[&str]) -> String {
    let mut out = key.to_string();
    for a in args {
        out.push('\u{1f}');
        out.push_str(a);
    }
    out
}

fn as_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

impl Settings {
    pub fn parse(json: &str) -> Result<Self, String> {
        let mut s = Self::default();
        let root: Value = if json.trim().is_empty() {
            Value::Object(Default::default())
        } else {
            serde_json::from_str(json)
                .map_err(|e| say("error.settings_not_json", &[&e.to_string()]))?
        };
        let Value::Object(map) = root else {
            return Err(say("error.settings_not_object", &[]));
        };
        for (k, v) in &map {
            let t = as_text(v);
            match k.as_str() {
                "bios" => match t.as_str() {
                    "cdi220b" | "cdi200" | "cdi490a" | "custom" => s.bios = t,
                    _ => return Err(say("error.bad_setting", &[k, &t])),
                },
                "dvc" => match t.as_str() {
                    "off" | "false" => s.dvc = false,
                    "on" | "true" => s.dvc = true,
                    _ => return Err(say("error.bad_setting", &[k, &t])),
                },
                "region" => match t.as_str() {
                    "auto" => s.region = RegionSetting::Auto,
                    "pal" => s.region = RegionSetting::Pal,
                    "ntsc" => s.region = RegionSetting::Ntsc,
                    _ => return Err(say("error.bad_setting", &[k, &t])),
                },
                "controller" => match t.as_str() {
                    "gamepad" => s.controller = ControllerMode::Gamepad,
                    "pointer" => s.controller = ControllerMode::Pointer,
                    _ => return Err(say("error.bad_setting", &[k, &t])),
                },
                "video_levels" => match t.as_str() {
                    "full" => s.studio_levels = false,
                    "studio" => s.studio_levels = true,
                    _ => return Err(say("error.bad_setting", &[k, &t])),
                },
                "deinterlace" => match t.as_str() {
                    "true" | "1" | "on" => s.deinterlace = true,
                    "false" | "0" | "off" => s.deinterlace = false,
                    _ => return Err(say("error.bad_setting", &[k, &t])),
                },
                "rtc_start" => {
                    s.rtc_start = t
                        .parse::<u64>()
                        .map_err(|_| say("error.bad_setting", &[k, &t]))?;
                }
                _ => {}
            }
        }
        Ok(s)
    }
}

struct CoreState {
    machine: Option<Machine>,
    running: bool,
    video_mode: VideoMode,
    controller: ControllerMode,
    deinterlace: bool,
    deinterlacer: Deinterlacer,
    present_fb: Vec<u32>,
    mix: Vec<(f32, f32)>,
    pcm: Vec<i16>,
    audio_pairs: i32,
    frame_count: u64,
    rtc_start: u64,
    // Input state
    buttons: u64,
    prev_buttons: u64,
    axes: [i32; NUM_AXES as usize],
    ptr_x: i32,
    ptr_y: i32,
    sent_ptr: (i32, i32, u8),
    pad_speed: PadSpeed,
    input_was_read: bool,
    // Multi-disc state
    discs: Vec<String>,
    disc_labels: Vec<Vec<u8>>,
    selected_disc: usize,
    inserted_disc: Option<usize>,
    tray_open: bool,
    drive_light: bool,
    // Save data snapshot for GetSaveDataFile*
    save_name: Vec<u8>,
    save_buf: Vec<u8>,
}

static mut CORE: Option<CoreState> = None;
static mut LAST_ERROR: Vec<u8> = Vec::new();
static BLACK_FB: [u32; SCREEN_WIDTH * SCREEN_HEIGHT] = [0xFF00_0000; SCREEN_WIDTH * SCREEN_HEIGHT];
static SILENCE: [i16; MAX_AUDIO_PAIRS * 2] = [0; MAX_AUDIO_PAIRS * 2];

#[allow(static_mut_refs)]
fn core_opt() -> &'static mut Option<CoreState> {
    unsafe { &mut CORE }
}

#[allow(static_mut_refs)]
fn fail(why: String) -> i32 {
    eprintln!("opencdi core: {why}");
    unsafe {
        LAST_ERROR = CString::new(why.replace('\0', " "))
            .unwrap_or_default()
            .into_bytes_with_nul();
        CORE = None;
    }
    0
}

fn read_mount(name: &str) -> Result<Vec<u8>, String> {
    std::fs::read(name).map_err(|e| say("error.not_read", &[name, &e.to_string()]))
}

fn slot_files(id: &str) -> Vec<String> {
    let Ok(text) = std::fs::read("slots") else {
        return Vec::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(&text) else {
        return Vec::new();
    };
    let Some(Value::Array(arr)) = map.get(id) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|v| v.as_str().map(String::from))
        .collect()
}

fn resolve_mounted(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    if Path::new(base).is_file() {
        base.to_string()
    } else {
        name.to_string()
    }
}

fn choose_video_mode(setting: RegionSetting, m: &Machine, disc_name: Option<&str>) -> VideoMode {
    match setting {
        RegionSetting::Pal => VideoMode::Pal,
        RegionSetting::Ntsc => VideoMode::Ntsc,
        RegionSetting::Auto => {
            if let Some(cd) = m.bus.cdrom.as_ref() {
                if let Some(is_ntsc) = cd.disc_ntsc_hint {
                    return if is_ntsc { VideoMode::Ntsc } else { VideoMode::Pal };
                }
            }
            if let Some(name) = disc_name {
                let lower = name.to_ascii_lowercase();
                if lower.contains("(usa)") || lower.contains("(ntsc)") || lower.contains("(japan)") {
                    return VideoMode::Ntsc;
                }
            }
            VideoMode::Pal
        }
    }
}

fn make_disc_label(path: &str) -> Vec<u8> {
    let base = path.rsplit('/').next().unwrap_or(path);
    CString::new(base.replace('\0', " "))
        .unwrap_or_default()
        .into_bytes_with_nul()
}

fn seed_clock(m: &mut Machine, rtc_start: u64) {
    let dt = civil_from_unix_secs(rtc_start);
    m.bus.set_rtc_datetime(dt);
}

#[unsafe(no_mangle)]
#[allow(static_mut_refs)]
pub extern "C" fn Init() -> i32 {
    unsafe {
        LAST_ERROR.clear();
        CORE = None;
    }

    let settings = match std::fs::read("settings") {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            match Settings::parse(&text) {
                Ok(s) => s,
                Err(e) => return fail(e),
            }
        }
        Err(_) => Settings::default(),
    };

    mcd212::set_studio_levels(settings.studio_levels);

    // System BIOS ROM: mounted as "bios.rom" by Chimera firmware manager.
    let bios_path = if Path::new("bios.rom").is_file() {
        "bios.rom"
    } else {
        return fail(say("error.no_bios", &[]));
    };

    let bios_bytes = match read_mount(bios_path) {
        Ok(b) => b,
        Err(e) => return fail(e),
    };
    let bios_img = if bios::is_zip(&bios_bytes) {
        match bios::best_in_zip(&bios_bytes) {
            Ok((_, img)) => img,
            Err(e) => return fail(say("error.bad_bios", &[&e])),
        }
    } else {
        bios::inspect(bios_bytes)
    };
    if bios_img.report.status == bios::Status::Error {
        return fail(say("error.bad_bios", &[&bios_img.report.message]));
    }
    if settings.bios == "cdi490a" && bios_img.report.board != Some(bios::Board::Mono4) {
        return fail(say("error.bad_bios", &["selected cdi490a but ROM is not Mono-IV"]));
    }

    let mut m = Machine::new();
    // Never write NVRAM directly to host disk inside the sandbox.
    m.bus.nvram.persist = false;
    m.load_bios_image(&bios_img);
    if let Some(m4) = m.bus.mono4.as_deref_mut() {
        m4.nvram.save_path = None;
    }

    // Optional DVC cartridge ROM (vmpega.rom on Mono-I, impega.rom on Mono-IV).
    if settings.dvc {
        if !Path::new("dvc.rom").is_file() {
            return fail(say("error.no_dvc", &[]));
        }
        if let Err(e) = m.load_dvc("dvc.rom") {
            return fail(say("error.bad_dvc", &[&e.to_string()]));
        }
    }

    // Discs: project "cd" slot, or standalone rom.name / rom.iso fallback.
    let mut discs: Vec<String> = slot_files("cd")
        .into_iter()
        .map(|f| resolve_mounted(&f))
        .collect();
    if discs.is_empty() {
        if let Ok(n) = std::fs::read("rom.name") {
            let name = String::from_utf8_lossy(&n).trim().to_string();
            if !name.is_empty() {
                let p = resolve_mounted(&name);
                if Path::new(&p).is_file() {
                    discs.push(p);
                }
            }
        }
    }
    if discs.is_empty() && Path::new("rom.iso").is_file() {
        discs.push("rom.iso".to_string());
    }

    // Validate all discs exist and load disc 0 if any.
    for d in &discs {
        if !Path::new(d).is_file() {
            return fail(say("error.not_read", &[d, "file not found"]));
        }
    }
    let inserted_disc = if let Some(first) = discs.first() {
        if let Err(e) = m.load_disc(first) {
            return fail(say("error.bad_disc", &[first, &e.to_string()]));
        }
        Some(0)
    } else {
        None
    };

    let video_mode = choose_video_mode(
        settings.region,
        &m,
        discs.first().map(|s| s.as_str()),
    );
    m.set_video_mode(video_mode);

    // Optional NVRAM save data from savedata slot (before seeding deterministic RTC).
    if let Some(save_file) = slot_files("savedata").first() {
        let p = resolve_mounted(save_file);
        match read_mount(&p) {
            Ok(bytes) => {
                if let Some(m4) = m.bus.mono4.as_deref_mut() {
                    m4.nvram.load_bytes(&bytes);
                } else {
                    let len = bytes.len().min(m.bus.nvram.ram.len());
                    m.bus.nvram.ram[..len].copy_from_slice(&bytes[..len]);
                }
            }
            Err(e) => return fail(e),
        }
    }

    // Always seed deterministic virtual RTC (never host wall clock).
    seed_clock(&mut m, settings.rtc_start);
    m.reset();

    let disc_labels = discs.iter().map(|d| make_disc_label(d)).collect();

    *core_opt() = Some(CoreState {
        machine: Some(m),
        running: true,
        video_mode,
        controller: settings.controller,
        deinterlace: settings.deinterlace,
        deinterlacer: Deinterlacer::new(),
        present_fb: vec![0xFF00_0000; SCREEN_WIDTH * SCREEN_HEIGHT],
        mix: Vec::with_capacity(MAX_AUDIO_PAIRS),
        pcm: vec![0; MAX_AUDIO_PAIRS * 2],
        audio_pairs: 0,
        frame_count: 0,
        rtc_start: settings.rtc_start,
        buttons: 0,
        prev_buttons: 0,
        axes: [32768, 32768],
        ptr_x: START_X,
        ptr_y: START_Y,
        sent_ptr: (START_X, START_Y, 0),
        pad_speed: PadSpeed::Medium,
        input_was_read: false,
        discs,
        disc_labels,
        selected_disc: 0,
        inserted_disc,
        tray_open: false,
        drive_light: false,
        save_name: b"nvram.bin\0".to_vec(),
        save_buf: Vec::new(),
    });
    1
}

#[unsafe(no_mangle)]
#[allow(static_mut_refs)]
pub extern "C" fn GetLoadError() -> *const u8 {
    unsafe {
        if LAST_ERROR.is_empty() {
            b"\0".as_ptr()
        } else {
            LAST_ERROR.as_ptr()
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn IsButtonActive(index: i32) -> i32 {
    let Some(c) = core_opt().as_ref() else {
        return 1;
    };
    match index as u32 {
        BTN_RESET => 1,
        BTN_PREV_DISC | BTN_NEXT_DISC | BTN_DISC_SWAP => (c.discs.len() > 1) as i32,
        BTN_UP | BTN_DOWN | BTN_LEFT | BTN_RIGHT | BTN_SPEED => {
            (c.controller == ControllerMode::Gamepad) as i32
        }
        BTN_1_WIRE | BTN_2_WIRE | BTN_3_WIRE => 1,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn IsAxisActive(index: i32) -> i32 {
    let Some(c) = core_opt().as_ref() else {
        return 1;
    };
    if index >= 0 && index < NUM_AXES {
        (c.controller == ControllerMode::Pointer) as i32
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn SetButton(index: i32, state: i32) {
    let Some(c) = core_opt().as_mut() else { return };
    if (0..NUM_BUTTONS).contains(&index) {
        let bit = 1u64 << (index as u32);
        if state != 0 {
            c.buttons |= bit;
        } else {
            c.buttons &= !bit;
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn SetAxis(index: i32, value: i32) {
    let Some(c) = core_opt().as_mut() else { return };
    if let Some(slot) = c.axes.get_mut(index as usize) {
        *slot = value;
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn SetRenderingEnabled(_enabled: i32) {
    // MCD-212 scanlines execute ICA/DCA programs and raise display interrupts,
    // so every scanline must run even in turbo mode to keep savestates
    // bit-identical whether drawn or not.
}

fn btn(mask: u64, wire: u32) -> bool {
    (mask & (1u64 << wire)) != 0
}

fn rising(now: u64, prev: u64, wire: u32) -> bool {
    btn(now, wire) && !btn(prev, wire)
}

fn handle_console_controls(c: &mut CoreState) {
    let now = c.buttons;
    let prev = c.prev_buttons;

    // Reset button (rising edge).
    if rising(now, prev, BTN_RESET) {
        if let Some(m) = c.machine.as_mut() {
            m.bus.reset_system();
            seed_clock(m, c.rtc_start);
            m.reset();
            c.ptr_x = START_X;
            c.ptr_y = START_Y;
            c.sent_ptr = (START_X, START_Y, 0);
            c.deinterlacer.reset();
        }
    }

    // Multi-disc swap controls when > 1 disc mounted.
    if c.discs.len() > 1 {
        if rising(now, prev, BTN_PREV_DISC) {
            c.selected_disc = if c.selected_disc == 0 {
                c.discs.len() - 1
            } else {
                c.selected_disc - 1
            };
        }
        if rising(now, prev, BTN_NEXT_DISC) {
            c.selected_disc = (c.selected_disc + 1) % c.discs.len();
        }
        let want_open = btn(now, BTN_DISC_SWAP);
        if want_open && !c.tray_open {
            c.tray_open = true;
            c.inserted_disc = None;
            if let Some(m) = c.machine.as_mut() {
                m.bus.eject_cdrom();
            }
        } else if !want_open && c.tray_open {
            c.tray_open = false;
            let idx = c.selected_disc;
            if let (Some(m), Some(path)) = (c.machine.as_mut(), c.discs.get(idx)) {
                if m.bus.change_disc(path).is_ok() {
                    c.inserted_disc = Some(idx);
                }
            }
        }
    }
}

fn apply_player_input(c: &mut CoreState) {
    let Some(m) = c.machine.as_mut() else { return };
    let now = c.buttons;
    let prev = c.prev_buttons;

    if m.bus.slave.device_mouse_updated {
        m.bus.slave.device_mouse_updated = false;
        c.ptr_x = m.bus.slave.device_mouse_x;
        c.ptr_y = m.bus.slave.device_mouse_y;
        c.sent_ptr.0 = c.ptr_x;
        c.sent_ptr.1 = c.ptr_y;
    }

    let mut over = (0i32, 0i32);
    match c.controller {
        ControllerMode::Gamepad => {
            if rising(now, prev, BTN_SPEED) {
                c.pad_speed = c.pad_speed.next();
            }
            let step = c.pad_speed.pixels_per_frame();
            let dx = (btn(now, BTN_RIGHT) as i32 - btn(now, BTN_LEFT) as i32) * step;
            let dy = (btn(now, BTN_DOWN) as i32 - btn(now, BTN_UP) as i32) * step;
            let nx = c.ptr_x + dx;
            let ny = c.ptr_y + dy;
            c.ptr_x = nx.clamp(0, MAX_X);
            c.ptr_y = ny.clamp(0, MAX_Y);
            over = (nx - c.ptr_x, ny - c.ptr_y);
        }
        ControllerMode::Pointer => {
            let ax = c.axes[AXIS_PTR_X].clamp(0, 65535);
            let ay = c.axes[AXIS_PTR_Y].clamp(0, 65535);
            c.ptr_x = ((ax * SCREEN_WIDTH as i32) / 65536).clamp(0, MAX_X);
            c.ptr_y = ((ay * SCREEN_HEIGHT as i32) / 65536).clamp(0, MAX_Y);
        }
    }

    let mut bmask = 0u8;
    if btn(now, BTN_1_WIRE) {
        bmask |= BTN_1;
    }
    if btn(now, BTN_2_WIRE) {
        bmask |= BTN_2;
    }
    if btn(now, BTN_3_WIRE) {
        bmask |= BTN_3;
    }

    let target = (c.ptr_x, c.ptr_y, bmask);
    let changed = target != c.sent_ptr;
    c.sent_ptr = target;
    match m.bus.mono4.as_deref_mut() {
        Some(m4) => {
            if changed {
                m4.ikat.update_pointer(target.0, target.1, target.2);
            }
            if over != (0, 0) {
                m4.ikat.push_pointer(over.0, over.1);
            }
        }
        None if changed => m.bus.slave.update_mouse(target.0, target.1, target.2),
        None => {}
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn FrameAdvance(buttons: u64) {
    let Some(c) = core_opt().as_mut() else { return };
    if !c.running {
        return;
    }
    c.buttons = buttons;

    handle_console_controls(c);
    apply_player_input(c);

    let Some(m) = c.machine.as_mut() else { return };
    m.bus.slave.input_polled = false;
    if let Some(m4) = m.bus.mono4.as_deref_mut() {
        m4.ikat.input_polled = false;
    }
    let cdic_cmd_before = m.bus.cdic.command;

    m.run_frame();

    c.input_was_read = m.bus.slave.input_polled
        || m.bus.mono4.as_deref().is_some_and(|m4| m4.ikat.input_polled);
    c.drive_light = m.bus.cdic.command != 0
        || cdic_cmd_before != 0
        || m.bus.mono4.as_deref().is_some_and(|m4| m4.ciap.drive_active);

    // Always drain audio every frame so machine state stays identical in turbo mode.
    c.mix.clear();
    m.drain_audio(&mut c.mix);
    let pairs = c.mix.len().min(MAX_AUDIO_PAIRS);
    for (i, &(l, r)) in c.mix.iter().take(pairs).enumerate() {
        c.pcm[i * 2] = audio::to_i16(l);
        c.pcm[i * 2 + 1] = audio::to_i16(r);
    }
    c.audio_pairs = pairs as i32;

    // Presentation deinterlacer (only mutates presentation buffer if enabled; always
    // runs identically when deinterlace is true so turbo states stay bit-identical).
    if c.deinterlace {
        let (interlaced, odd_field, y_offset) = m.bus.mcd212.display_interlace_info();
        let fb = c
            .deinterlacer
            .process(m.framebuffer(), interlaced, odd_field, y_offset, true);
        c.present_fb.copy_from_slice(&fb[..SCREEN_WIDTH * SCREEN_HEIGHT]);
    }

    c.prev_buttons = c.buttons;
    c.frame_count += 1;
}

#[unsafe(no_mangle)]
pub extern "C" fn IsRunning() -> i32 {
    core_opt().as_ref().map_or(0, |c| c.running as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn InputWasRead() -> i32 {
    core_opt().as_ref().map_or(0, |c| c.input_was_read as i32)
}

#[unsafe(no_mangle)]
pub extern "C" fn GetFrameCount() -> u64 {
    core_opt().as_ref().map_or(0, |c| c.frame_count)
}

#[unsafe(no_mangle)]
pub extern "C" fn GetExecutedTicks() -> u64 {
    core_opt()
        .as_ref()
        .and_then(|c| c.machine.as_ref())
        .map_or(0, |m| m.instructions)
}

#[unsafe(no_mangle)]
pub extern "C" fn GetMachineTimeNs() -> u64 {
    let Some(c) = core_opt().as_ref() else { return 0 };
    let num = c.video_mode.total_scanlines() as u128 * c.video_mode.cycles_per_scanline() as u128;
    let den = (75u128) * (c.video_mode.cycles_per_sector() as u128);
    ((c.frame_count as u128 * num * 1_000_000_000u128) / den) as u64
}

// ---- Video ------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn GetVideoBgra() -> *const u8 {
    let Some(c) = core_opt().as_ref() else {
        return BLACK_FB.as_ptr() as *const u8;
    };
    if c.deinterlace {
        return c.present_fb.as_ptr() as *const u8;
    }
    match c.machine.as_ref() {
        Some(m) => m.framebuffer().as_ptr() as *const u8,
        None => BLACK_FB.as_ptr() as *const u8,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetVideoWidth() -> i32 {
    SCREEN_WIDTH as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn GetVideoHeight() -> i32 {
    SCREEN_HEIGHT as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn GetVsyncNumerator() -> i32 {
    let mode = core_opt().as_ref().map_or(VideoMode::Pal, |c| c.video_mode);
    (75u32 * mode.cycles_per_sector()) as i32
}

#[unsafe(no_mangle)]
pub extern "C" fn GetVsyncDenominator() -> i32 {
    let mode = core_opt().as_ref().map_or(VideoMode::Pal, |c| c.video_mode);
    (mode.total_scanlines() as u32 * mode.cycles_per_scanline()) as i32
}

// ---- Audio ------------------------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn GetAudio() -> *const i16 {
    match core_opt().as_ref() {
        Some(c) if c.audio_pairs > 0 => c.pcm.as_ptr(),
        _ => SILENCE.as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetAudioSampleCount() -> i32 {
    core_opt().as_ref().map_or(0, |c| c.audio_pairs)
}

// ---- Save Data (NVRAM export) -----------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn GetSaveDataFileCount() -> i32 {
    let Some(c) = core_opt().as_mut() else { return 0 };
    let Some(m) = c.machine.as_ref() else { return 0 };
    c.save_buf.clear();
    if let Some(m4) = m.bus.mono4.as_deref() {
        c.save_buf.extend_from_slice(&m4.nvram.ram);
    } else {
        c.save_buf.extend_from_slice(&m.bus.nvram.ram);
    }
    1
}

#[unsafe(no_mangle)]
pub extern "C" fn GetSaveDataFileName(i: i32) -> *const u8 {
    match core_opt().as_ref() {
        Some(c) if i == 0 => c.save_name.as_ptr(),
        _ => b"\0".as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetSaveDataFileSize(i: i32) -> i64 {
    match core_opt().as_ref() {
        Some(c) if i == 0 => c.save_buf.len() as i64,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetSaveDataFileBuffer(i: i32) -> *const u8 {
    match core_opt().as_ref() {
        Some(c) if i == 0 && !c.save_buf.is_empty() => c.save_buf.as_ptr(),
        _ => std::ptr::null(),
    }
}

// ---- Memory Domains (RAM Watch, RAM Search, Hex Editor) ---------------------

#[unsafe(no_mangle)]
pub extern "C" fn GetMemoryDomainCount() -> i32 {
    if core_opt().as_ref().and_then(|c| c.machine.as_ref()).is_some() {
        5
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetMemoryDomainName(i: i32) -> *const u8 {
    match i {
        0 => b"Plane A RAM\0".as_ptr(),
        1 => b"Plane B RAM\0".as_ptr(),
        2 => b"System RAM\0".as_ptr(),
        3 => b"NVRAM\0".as_ptr(),
        4 => b"CDIC RAM\0".as_ptr(),
        _ => b"\0".as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetMemoryDomainPtr(i: i32) -> *const u8 {
    let Some(m) = core_opt().as_ref().and_then(|c| c.machine.as_ref()) else {
        return std::ptr::null();
    };
    match i {
        0 => m.bus.mcd212.plane_a.as_ptr(),
        1 => m.bus.mcd212.plane_b.as_ptr(),
        2 => m.bus.sys_ram.as_ptr(),
        3 => match m.bus.mono4.as_deref() {
            Some(m4) => m4.nvram.ram.as_ptr(),
            None => m.bus.nvram.ram.as_ptr(),
        },
        4 => m.bus.cdic.ram.as_ptr(),
        _ => std::ptr::null(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetMemoryDomainSize(i: i32) -> i64 {
    let Some(m) = core_opt().as_ref().and_then(|c| c.machine.as_ref()) else {
        return 0;
    };
    match i {
        0 => m.bus.mcd212.plane_a.len() as i64,
        1 => m.bus.mcd212.plane_b.len() as i64,
        2 => m.bus.sys_ram.len() as i64,
        3 => match m.bus.mono4.as_deref() {
            Some(m4) => m4.nvram.ram.len() as i64,
            None => m.bus.nvram.ram.len() as i64,
        },
        4 => m.bus.cdic.ram.len() as i64,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetMemoryDomainWritable(i: i32) -> i32 {
    ((0..5).contains(&i)) as i32
}

// ---- Drive Status (CD-i optical drive) --------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn GetDriveCount() -> i32 {
    match core_opt().as_ref() {
        Some(c) if !c.discs.is_empty() => 1,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetDriveName(d: i32) -> *const u8 {
    if d == 0 && GetDriveCount() > 0 {
        b"CD-i Drive\0".as_ptr()
    } else {
        b"\0".as_ptr()
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetDriveLight(d: i32) -> i32 {
    match core_opt().as_ref() {
        Some(c) if d == 0 && !c.discs.is_empty() => c.drive_light as i32,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetDriveMediaCount(d: i32) -> i32 {
    match core_opt().as_ref() {
        Some(c) if d == 0 => c.discs.len() as i32,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetDriveMediaName(d: i32, m: i32) -> *const u8 {
    match core_opt().as_ref() {
        Some(c) if d == 0 => c
            .disc_labels
            .get(m as usize)
            .map_or(b"\0".as_ptr(), |b| b.as_ptr()),
        _ => b"\0".as_ptr(),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetDriveMediaSelected(d: i32) -> i32 {
    match core_opt().as_ref() {
        Some(c) if d == 0 && !c.discs.is_empty() => c.selected_disc as i32,
        _ => -1,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetDriveMediaInserted(d: i32) -> i32 {
    match core_opt().as_ref() {
        Some(c) if d == 0 => c.inserted_disc.map_or(-1, |i| i as i32),
        _ => -1,
    }
}

// ---- CPU Registers (68000 / SCC68070, for kit.registers window) -------------

const REG_NAMES: [&[u8]; 18] = [
    b"D0\0", b"D1\0", b"D2\0", b"D3\0", b"D4\0", b"D5\0", b"D6\0", b"D7\0",
    b"A0\0", b"A1\0", b"A2\0", b"A3\0", b"A4\0", b"A5\0", b"A6\0", b"A7\0",
    b"PC\0", b"SR\0",
];

#[unsafe(no_mangle)]
pub extern "C" fn GetRegisterCount() -> i32 {
    if core_opt().as_ref().and_then(|c| c.machine.as_ref()).is_some() {
        REG_NAMES.len() as i32
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetRegisterName(i: i32) -> *const u8 {
    REG_NAMES
        .get(i as usize)
        .map_or(b"\0".as_ptr(), |s| s.as_ptr())
}

#[unsafe(no_mangle)]
pub extern "C" fn GetRegisterValue(i: i32) -> u64 {
    let Some(m) = core_opt().as_ref().and_then(|c| c.machine.as_ref()) else {
        return 0;
    };
    match i {
        0..=15 => m.cpu.dar[i as usize] as u64,
        16 => m.cpu.pc as u64,
        17 => m.cpu.get_sr() as u64,
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn GetBoardKind() -> i32 {
    match core_opt()
        .as_ref()
        .and_then(|c| c.machine.as_ref())
        .map(|m| m.bus.board)
    {
        Some(BoardKind::Mono4) => 4,
        Some(BoardKind::Mono1) => 1,
        None => 0,
    }
}

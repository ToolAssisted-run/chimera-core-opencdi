//! Native reference driver for OpenCDi: links the exact same `opencdi_guest`
//! crate natively (without miniBox) and runs the same sequence of calls as
//! `run-wbx`, printing FNV-1a hashes of RAM domains, video, audio, and ticks.

use opencdi_guest as core;
use std::collections::BTreeMap;
use std::env;
use std::ffi::CStr;
use std::fs;
use std::path::Path;

fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn cstr(ptr: *const u8) -> String {
    if ptr.is_null() {
        return String::new();
    }
    unsafe { CStr::from_ptr(ptr as *const std::ffi::c_char) }
        .to_string_lossy()
        .into_owned()
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        eprintln!("usage: run-native <work-dir> [--frames N] [--press START:LEN:WIRE] [--axis FRAME:IDX:VAL] [--dump-domain NAME OUT] [--export-save DIR] [--stall-ms N]");
        std::process::exit(2);
    }

    let workdir = &args[1];
    let mut frames: u64 = 60;
    let mut presses: Vec<(u64, u64, u32)> = Vec::new();
    let mut axes: BTreeMap<(u64, i32), i32> = BTreeMap::new();
    let mut dumps: Vec<(String, String)> = Vec::new();
    let mut export_save: Option<String> = None;
    let mut stall_ms: u64 = 0;

    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--frames" => {
                frames = args[i + 1].parse().expect("bad --frames");
                i += 2;
            }
            "--press" => {
                let parts: Vec<&str> = args[i + 1].split(':').collect();
                let s: u64 = parts[0].parse().unwrap();
                let l: u64 = parts[1].parse().unwrap();
                let w: u32 = parts[2].parse().unwrap();
                presses.push((s, l, w));
                i += 2;
            }
            "--axis" => {
                let parts: Vec<&str> = args[i + 1].split(':').collect();
                let f: u64 = parts[0].parse().unwrap();
                let idx: i32 = parts[1].parse().unwrap();
                let val: i32 = parts[2].parse().unwrap();
                axes.insert((f, idx), val);
                i += 2;
            }
            "--dump-domain" => {
                dumps.push((args[i + 1].clone(), args[i + 2].clone()));
                i += 3;
            }
            "--export-save" => {
                export_save = Some(args[i + 1].clone());
                i += 2;
            }
            "--stall-ms" => {
                stall_ms = args[i + 1].parse().unwrap();
                i += 2;
            }
            other => {
                eprintln!("unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    let abs_dumps: Vec<(String, std::path::PathBuf)> = dumps
        .into_iter()
        .map(|(n, p)| {
            let pb = if Path::new(&p).is_absolute() {
                p.into()
            } else {
                env::current_dir().unwrap().join(p)
            };
            (n, pb)
        })
        .collect();
    let abs_export = export_save.map(|p| {
        if Path::new(&p).is_absolute() {
            std::path::PathBuf::from(p)
        } else {
            env::current_dir().unwrap().join(p)
        }
    });

    env::set_current_dir(workdir).expect("chdir workdir");

    if core::Init() == 0 {
        eprintln!("init failed: {}", cstr(core::GetLoadError()));
        std::process::exit(1);
    }

    let mut video_acc: u64 = 0xcbf29ce484222325;
    let mut audio_acc: u64 = 0xcbf29ce484222325;
    let mut polled_frames: u64 = 0;

    for f in 0..frames {
        if stall_ms > 0 && f == frames / 2 {
            std::thread::sleep(std::time::Duration::from_millis(stall_ms));
        }
        let mut mask: u64 = 0;
        for &(s, l, w) in &presses {
            if f >= s && f < s + l {
                mask |= 1u64 << w;
            }
        }
        for (&(af, idx), &val) in &axes {
            if af == f {
                core::SetAxis(idx, val);
            }
        }
        core::FrameAdvance(mask);
        if core::InputWasRead() != 0 {
            polled_frames += 1;
        }
        let w = core::GetVideoWidth() as usize;
        let h = core::GetVideoHeight() as usize;
        let fb = unsafe { std::slice::from_raw_parts(core::GetVideoBgra(), w * h * 4) };
        let fh = fnv1a(fb);
        video_acc ^= fh;
        video_acc = video_acc.wrapping_mul(0x100000001b3);

        let ac = core::GetAudioSampleCount() as usize;
        let pcm = unsafe { std::slice::from_raw_parts(core::GetAudio() as *const u8, ac * 4) };
        let ah = fnv1a(pcm);
        audio_acc ^= ah;
        audio_acc = audio_acc.wrapping_mul(0x100000001b3);
    }

    let n_dom = core::GetMemoryDomainCount();
    let mut dom_summary = Vec::new();
    for d in 0..n_dom {
        let name = cstr(core::GetMemoryDomainName(d));
        let ptr = core::GetMemoryDomainPtr(d);
        let size = core::GetMemoryDomainSize(d) as usize;
        let slice = if ptr.is_null() || size == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(ptr, size) }
        };
        dom_summary.push(format!("{name}={:016x}", fnv1a(slice)));
        for (want, out_path) in &abs_dumps {
            if want == &name {
                fs::write(out_path, slice).expect("write domain dump");
            }
        }
    }

    if let Some(dir) = abs_export {
        fs::create_dir_all(&dir).expect("mkdir export");
        let n = core::GetSaveDataFileCount();
        for s in 0..n {
            let name = cstr(core::GetSaveDataFileName(s));
            let size = core::GetSaveDataFileSize(s) as usize;
            let ptr = core::GetSaveDataFileBuffer(s);
            if !ptr.is_null() && size > 0 {
                let bytes = unsafe { std::slice::from_raw_parts(ptr, size) };
                fs::write(dir.join(name), bytes).expect("write save export");
            }
        }
    }

    println!(
        "frames={} ticks={} time_ns={} polled={} video={:016x} audio={:016x} domains=[{}]",
        core::GetFrameCount(),
        core::GetExecutedTicks(),
        core::GetMachineTimeNs(),
        polled_frames,
        video_acc,
        audio_acc,
        dom_summary.join(",")
    );
}

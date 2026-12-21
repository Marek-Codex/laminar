//! Diagnostic inspector, orphan cleaner, and animated GPU + Audio test sender for Laminar & Spout2.

use laminar_d3d11::{LaminarReceiver, LaminarSender, PollStatus, SenderSelector};
use laminar_proto::types::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT};
use laminar_proto::{
    clean_all_orphans, discover_streams, dxgi_format_name, qpc_now_ns, AlphaMode, BroadcastMode,
    ColorSpace, ProtocolKind,
};
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device, ID3D11Texture2D, D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;

fn arg_val<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.windows(2)
        .find(|w| w[0] == flag)
        .map(|w| w[1].as_str())
}

fn now_ns() -> u64 {
    qpc_now_ns()
}

fn cmd_list(args: &[String]) {
    let as_json = args.iter().any(|a| a == "--json");
    let streams = discover_streams();
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&streams).unwrap_or_else(|_| "[]".to_string())
        );
        return;
    }
    if streams.is_empty() {
        println!("No active Laminar or Spout2 senders found.");
        return;
    }
    println!(
        "{:<28} {:<14} {:<11} {:<10} {:<8} {:<6} {:<8}",
        "NAME", "PROTOCOL", "SIZE", "FORMAT", "ALPHA", "AUDIO", "FRAME"
    );
    println!("{}", "-".repeat(92));
    for s in streams {
        let proto = match (s.protocol, s.also_spout2) {
            (ProtocolKind::LaminarV1, true) => "Laminar+Spout2",
            (ProtocolKind::LaminarV1, false) => "Laminar v1",
            (ProtocolKind::Spout2, _) => "Spout2",
        };
        let alpha = match s.alpha_mode {
            AlphaMode::Premultiplied => "Premult",
            AlphaMode::Straight => "Straight",
            AlphaMode::Opaque => "Opaque",
        };
        println!(
            "{:<28} {:<14} {:<11} {:<10} {:<8} {:<6} {:<8}",
            s.name,
            proto,
            format!("{}x{}", s.width, s.height),
            dxgi_format_name(s.dxgi_format),
            alpha,
            if s.has_audio { "Yes" } else { "-" },
            s.frame_number
        );
    }
}

fn cmd_clean() {
    let (laminar_n, spout_n) = clean_all_orphans();
    println!("Cleaned {laminar_n} orphaned Laminar slot(s) and {spout_n} orphaned Spout2 slot(s).");
}

fn render_test_card_bgra(buf: &mut [u8], w: u32, h: u32, frame: u64) {
    let cx = w as f32 * 0.5;
    let cy = h as f32 * 0.5;
    let max_r = (w.min(h) as f32) * 0.44;
    let shift = (frame as f32 * 2.5) % (w as f32);

    for y in 0..h {
        for x in 0..w {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let alpha_f = (1.0 - ((dist - max_r + 8.0) / 10.0)).clamp(0.0, 1.0);

            let bar = ((x as f32 + shift) / w as f32) % 1.0;
            let r_s = 0.15 + 0.85 * bar;
            let g_s = 0.35 + 0.55 * (1.0 - y as f32 / h.max(1) as f32);
            let b_s = 0.92;

            // Progress pulse bar near the bottom inside the circle.
            let pulse = y > h * 3 / 4 && y < h * 3 / 4 + 14 && ((x as f32) < (bar * w as f32));
            let (rf, gf, bf) = if pulse {
                (1.0, 1.0, 1.0)
            } else {
                (r_s, g_s, b_s)
            };

            // Premultiplied alpha BGRA8.
            let b = (bf * alpha_f * 255.0).round() as u8;
            let g = (gf * alpha_f * 255.0).round() as u8;
            let r = (rf * alpha_f * 255.0).round() as u8;
            let a = (alpha_f * 255.0).round() as u8;

            let idx = ((y * w + x) * 4) as usize;
            buf[idx] = b;
            buf[idx + 1] = g;
            buf[idx + 2] = r;
            buf[idx + 3] = a;
        }
    }
}

fn cmd_test_send(args: &[String]) {
    let name = arg_val(args, "--name").unwrap_or("Laminar Test Card");
    let width: u32 = arg_val(args, "--width")
        .and_then(|s| s.parse().ok())
        .unwrap_or(640)
        .clamp(16, 3840);
    let height: u32 = arg_val(args, "--height")
        .and_then(|s| s.parse().ok())
        .unwrap_or(360)
        .clamp(16, 2160);
    let fps: u32 = arg_val(args, "--fps")
        .and_then(|s| s.parse().ok())
        .unwrap_or(60)
        .clamp(1, 240);
    let max_frames: Option<u64> = arg_val(args, "--frames").and_then(|s| s.parse().ok());
    let mode = match arg_val(args, "--mode").unwrap_or("dual") {
        "laminar" => BroadcastMode::LaminarOnly,
        "spout2" => BroadcastMode::Spout2Only,
        _ => BroadcastMode::Dual,
    };
    let send_audio = !args.iter().any(|a| a == "--no-audio") && mode != BroadcastMode::Spout2Only;

    let mut sender =
        LaminarSender::new_standalone(name, mode, AlphaMode::Premultiplied, ColorSpace::Srgb)
            .expect("failed to initialize standalone D3D11 sender");
    println!(
        "Broadcasting \"{name}\" ({width}x{height} @ {fps} fps, mode={mode:?}, audio={send_audio})..."
    );

    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let frame_period = Duration::from_secs_f64(1.0 / fps as f64);
    let sample_rate = 48_000u32;
    let audio_frames_per_video = (sample_rate / fps).max(1);
    let mut audio_buf = vec![0.0f32; (audio_frames_per_video * 2) as usize];
    let mut phase = 0.0f64;
    let phase_step = std::f64::consts::TAU * 440.0 / sample_rate as f64;

    let mut frame = 0u64;
    loop {
        let start = Instant::now();
        frame += 1;
        render_test_card_bgra(&mut pixels, width, height, frame);
        let ts = now_ns();
        sender
            .submit_cpu_bytes(
                &pixels,
                width,
                height,
                width * 4,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                ts,
            )
            .expect("submit_cpu_bytes failed");

        if send_audio {
            for f in 0..audio_frames_per_video as usize {
                let s = (0.125 * phase.sin()) as f32; // -18 dBFS gentle 440 Hz tone
                audio_buf[f * 2] = s;
                audio_buf[f * 2 + 1] = s;
                phase += phase_step;
            }
            let _ = sender.submit_audio(&audio_buf, 2, sample_rate, ts);
        }

        if let Some(limit) = max_frames {
            if frame >= limit {
                println!("Sent {frame} frames; exiting cleanly.");
                break;
            }
        }
        let elapsed = start.elapsed();
        if elapsed < frame_period {
            std::thread::sleep(frame_period - elapsed);
        }
    }
}

fn gpu_adapter_name(device: &ID3D11Device) -> String {
    let Ok(dxgi_dev) = device.cast::<IDXGIDevice>() else {
        return "Unknown GPU".to_string();
    };
    let Ok(adapter) = (unsafe { dxgi_dev.GetAdapter() }) else {
        return "Unknown GPU".to_string();
    };
    let Ok(desc) = (unsafe { adapter.GetDesc() }) else {
        return "Unknown GPU".to_string();
    };
    let end = desc
        .Description
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(desc.Description.len());
    String::from_utf16_lossy(&desc.Description[..end])
}

fn create_gpu_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    dxgi_format: u32,
) -> Result<ID3D11Texture2D, String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT(dxgi_format as i32),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut tex))
            .map_err(|e| format!("CreateTexture2D({width}x{height}) failed: {e}"))?;
    }
    tex.ok_or_else(|| "CreateTexture2D returned null texture".to_string())
}

fn percentile_us(samples: &mut [u64], pct: f64) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    samples.sort_unstable();
    let idx = (((samples.len() - 1) as f64) * pct).round() as usize;
    samples[idx.min(samples.len() - 1)] as f64 / 1000.0
}

fn bench_video_scenario(
    label: &str,
    width: u32,
    height: u32,
    dxgi_format: u32,
    force_cross_gpu: bool,
    frames: usize,
) -> (f64, f64, f64) {
    let name = format!("LaminarBench_{}", std::process::id());
    let mut sender = LaminarSender::new_standalone(
        &name,
        BroadcastMode::LaminarOnly,
        AlphaMode::Opaque,
        ColorSpace::Srgb,
    )
    .expect("failed to initialize standalone D3D11 sender");
    let mut receiver = LaminarReceiver::new_standalone().expect("failed to initialize receiver");
    receiver.set_force_cross_gpu_fallback(force_cross_gpu);
    let selector = SenderSelector::Pinned(name);
    let tex = create_gpu_texture(sender.device(), width, height, dxgi_format)
        .expect("failed to allocate GPU source texture");

    // Warm up ring creation, NT handle / fence opening, and (if enabled) cross-GPU staging mirror.
    for _ in 0..20 {
        let ts = now_ns();
        sender
            .submit_texture(&tex, ts)
            .expect("warmup submit_texture failed");
        let _ = receiver.poll_frame(&selector);
    }

    let mut samples_ns = Vec::with_capacity(frames);
    let mut received = 0usize;
    for _ in 0..frames {
        let t0 = now_ns();
        sender
            .submit_texture(&tex, t0)
            .expect("bench submit_texture failed");
        if matches!(receiver.poll_frame(&selector), PollStatus::Updated(_)) {
            received += 1;
        }
        let t1 = now_ns();
        samples_ns.push(t1.saturating_sub(t0));
    }

    let p50 = percentile_us(&mut samples_ns, 0.50);
    let p99 = percentile_us(&mut samples_ns, 0.99);
    let max_fps = if p50 > 0.0 { 1_000_000.0 / p50 } else { 0.0 };
    println!(
        "{:<34} {:>9.1} {:>9.1} {:>10.0}   ({received}/{frames} frames)",
        label, p50, p99, max_fps
    );
    (p50, p99, max_fps)
}

fn bench_audio_ring(frames: usize) {
    let name = format!("LaminarBenchAudio_{}", std::process::id());
    let mut sender = LaminarSender::new_standalone(
        &name,
        BroadcastMode::LaminarOnly,
        AlphaMode::Opaque,
        ColorSpace::Srgb,
    )
    .expect("failed to initialize standalone D3D11 sender");
    let mut receiver = LaminarReceiver::new_standalone().expect("failed to initialize receiver");
    let selector = SenderSelector::Pinned(name);
    let tex = create_gpu_texture(sender.device(), 64, 64, DXGI_FORMAT_B8G8R8A8_UNORM)
        .expect("failed to allocate tiny GPU texture");

    let chunk_frames = 480usize; // 10 ms @ 48 kHz
    let tx_buf = vec![0.125f32; chunk_frames * 2];
    let mut rx_buf = Vec::with_capacity(chunk_frames * 2);

    // Publish initial video frame + audio chunk so the ring exists before the receiver attaches.
    let ts = now_ns();
    sender
        .submit_texture(&tex, ts)
        .expect("initial frame failed");
    sender
        .submit_audio(&tx_buf, 2, 48_000, ts)
        .expect("initial audio failed");
    let _ = receiver.poll_frame(&selector);
    for _ in 0..20 {
        let ts = now_ns();
        sender
            .submit_audio(&tx_buf, 2, 48_000, ts)
            .expect("audio warmup failed");
        let _ = receiver.poll_audio(&mut rx_buf, chunk_frames);
    }

    let mut samples_ns = Vec::with_capacity(frames);
    let mut got_chunks = 0usize;
    for _ in 0..frames {
        let t0 = now_ns();
        sender
            .submit_audio(&tx_buf, 2, 48_000, t0)
            .expect("audio bench submit failed");
        if receiver.poll_audio(&mut rx_buf, chunk_frames).is_some() {
            got_chunks += 1;
        }
        let t1 = now_ns();
        samples_ns.push(t1.saturating_sub(t0));
    }

    let p50 = percentile_us(&mut samples_ns, 0.50);
    let p99 = percentile_us(&mut samples_ns, 0.99);
    let rate = if p50 > 0.0 { 1_000_000.0 / p50 } else { 0.0 };
    println!(
        "{:<34} {:>9.1} {:>9.1} {:>10.0}   ({got_chunks}/{frames} chunks)",
        "48 kHz Stereo Audio (480f / 10ms)", p50, p99, rate
    );
}

fn cmd_bench(args: &[String]) {
    let frames: usize = arg_val(args, "--frames")
        .and_then(|s| s.parse().ok())
        .unwrap_or(500)
        .clamp(10, 50_000);

    let probe = LaminarSender::new_standalone(
        &format!("LaminarBenchProbe_{}", std::process::id()),
        BroadcastMode::LaminarOnly,
        AlphaMode::Opaque,
        ColorSpace::Srgb,
    )
    .expect("failed to probe GPU adapter");
    let gpu = gpu_adapter_name(probe.device());
    drop(probe);

    println!("Laminar Benchmark — GPU: {gpu} | {frames} iterations (+20 warmup)");
    println!(
        "{:<34} {:>9} {:>9} {:>10}",
        "SCENARIO", "p50 (µs)", "p99 (µs)", "MAX FPS/s"
    );
    println!("{}", "-".repeat(72));

    bench_video_scenario(
        "1920x1080 BGRA8 (Zero-Copy)",
        1920,
        1080,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        false,
        frames,
    );
    bench_video_scenario(
        "2560x1440 BGRA8 (Zero-Copy)",
        2560,
        1440,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        false,
        frames,
    );
    bench_video_scenario(
        "3840x2160 RGBA16F HDR (Zero-Copy)",
        3840,
        2160,
        DXGI_FORMAT_R16G16B16A16_FLOAT,
        false,
        frames,
    );
    bench_video_scenario(
        "1920x1080 BGRA8 (Cross-GPU)",
        1920,
        1080,
        DXGI_FORMAT_B8G8R8A8_UNORM,
        true,
        frames,
    );
    bench_audio_ring(frames);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let sub = args.get(1).map(String::as_str).unwrap_or("list");
    match sub {
        "list" => cmd_list(&args[2..]),
        "clean" => cmd_clean(),
        "test-send" => cmd_test_send(&args[2..]),
        "bench" => cmd_bench(&args[2..]),
        "-h" | "--help" | "help" => {
            println!("Usage:");
            println!("  laminar-cli list [--json]");
            println!("  laminar-cli clean");
            println!("  laminar-cli test-send [--name <name>] [--width <w>] [--height <h>] [--fps <fps>] [--frames <n>] [--mode dual|laminar|spout2] [--no-audio]");
            println!("  laminar-cli bench [--frames <n>]");
        }
        other => {
            eprintln!("Unknown command: {other}");
            std::process::exit(64);
        }
    }
}

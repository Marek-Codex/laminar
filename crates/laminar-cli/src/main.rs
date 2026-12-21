//! Diagnostic inspector, orphan cleaner, and animated GPU + Audio test sender for Laminar & Spout2.

use laminar_d3d11::LaminarSender;
use laminar_proto::types::DXGI_FORMAT_B8G8R8A8_UNORM;
use laminar_proto::{
    clean_all_orphans, discover_streams, dxgi_format_name, qpc_now_ns, AlphaMode, BroadcastMode,
    ColorSpace, ProtocolKind,
};
use std::time::{Duration, Instant};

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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let sub = args.get(1).map(String::as_str).unwrap_or("list");
    match sub {
        "list" => cmd_list(&args[2..]),
        "clean" => cmd_clean(),
        "test-send" => cmd_test_send(&args[2..]),
        "-h" | "--help" | "help" => {
            println!("Usage:");
            println!("  laminar-cli list [--json]");
            println!("  laminar-cli clean");
            println!("  laminar-cli test-send [--name <name>] [--width <w>] [--height <h>] [--fps <fps>] [--frames <n>] [--mode dual|laminar|spout2] [--no-audio]");
        }
        other => {
            eprintln!("Unknown command: {other}");
            std::process::exit(64);
        }
    }
}

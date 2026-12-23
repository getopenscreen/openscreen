//! Temporary check, never merged. One bounded real generation of three short passages.
//! `real_narration_check` only prints the plan. `real_narration_check --pay` runs it once.
use anyhow::{ensure, Context, Result};
use openscreen_app::{
    avatar_store,
    narration_generate::{self, Update},
    narration_media::{self as media, Inputs},
    settings_store as settings,
};
use openscreen_core::{document::migrate_v2_project_to_axcut_document, narration::Request};
use std::{fs, path::Path, process::Command, sync::atomic::AtomicBool, time::Instant};

const PASSAGES: [(f64, f64, &str); 3] = [
    (1., 1.4, "Bonjour"),
    (4., 5.3, "Je teste la voix."),
    (8., 10., "Les passages partent ensemble."),
];

fn main() -> Result<()> {
    let pay = std::env::args().any(|a| a == "--pay");
    // Read-only: the saved reference and settings. Everything is written elsewhere.
    let config = settings::default_app_config_dir();
    let profile = avatar_store::load_avatar_profile(&config);
    let audio = settings::load_persisted_settings(&config).tts_audio_config;
    println!("models: {} + {}", audio.fal_voice_model, audio.fal_video_model);
    let dir = std::env::temp_dir().join("openscreen-narration-real-check");
    fs::create_dir_all(&dir)?;
    let screen = dir.join("screen.mp4");
    let ffmpeg = settings::find_ffmpeg_binary().context("FFmpeg not found")?;
    if !screen.is_file() {
        let made = Command::new(&ffmpeg)
            .args(["-y", "-v", "error", "-f", "lavfi", "-i", "color=c=gray:s=640x360:d=12:r=25", "-c:v", "mpeg4"])
            .arg(&screen)
            .status()?;
        ensure!(made.success(), "test video failed");
    }
    let project = serde_json::json!({"version": 2, "videoPath": screen.to_string_lossy()});
    let mut doc = migrate_v2_project_to_axcut_document(
        &project.to_string(), "real-check", "Real check", "2026-01-01T00:00:00Z",
    )?;
    doc.timeline.clips[0].timeline_end_sec = 12.;
    doc.timeline.clips[0].source_end_sec = Some(12.);
    doc.assets[0].duration_sec = Some(12.);
    let state = Inputs { doc: &doc, settings_dir: &dir, avatar_profile: &profile, audio };
    let requests = PASSAGES.map(|(start, end, text)| Request {
        clip_id: doc.timeline.clips[0].id.clone(),
        start,
        end,
        text: text.into(),
        voice: true,
        camera: true,
        has_voice: false,
        missing_camera: false,
        missing_voice: false,
    });
    let plan = media::make_plan(&state, requests.into())?;
    println!("plan: {}", plan.review_json());
    ensure!(!plan.needs_clone(), "STOP: a paid voice clone would be needed");
    ensure!(
        plan.pending_voice_count() == 3 && plan.pending_camera_count() == 3,
        "STOP: expected exactly three paid passages"
    );
    if !pay {
        println!("dry run, nothing sent");
        return Ok(());
    }
    // Refuse a second paid run, whatever the outcome of the first.
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("paid-once"))
        .context("STOP: the paid run already happened")?;
    let vault = openscreen_win::vault::open_native_vault();
    let key = settings::resolve_tts_api_key(vault.as_ref(), "fal")?.0;
    ensure!(key.is_some(), "STOP: no fal.ai key");
    let clock = Instant::now();
    let last = std::cell::RefCell::new(String::new());
    let done = narration_generate::run(
        &dir,
        plan,
        &AtomicBool::new(false),
        |update: Update| {
            let line = format!("{update:?}");
            if *last.borrow() != line {
                println!("{:7.2}s {line}", clock.elapsed().as_secs_f64());
                *last.borrow_mut() = line;
            }
        },
        key.as_ref(),
    );
    println!("TOTAL {:.2}s", clock.elapsed().as_secs_f64());
    let done = done?;
    let seconds = |p: &Path| fs::read(p).ok().and_then(|b| settings::measure_wav_duration_sec(&b));
    for v in &done.voices {
        println!(
            "voice \"{}\" passage {:.2}s raw {:?} raw-file {} fitted-file {}",
            v.request.text, v.request.end - v.request.start, seconds(&v.raw),
            v.raw.display(), v.fitted.display()
        );
    }
    println!("camera {}", done.cameras[0].output.display());
    for entry in fs::read_dir(&done.dir)?.flatten() {
        let age = entry.metadata()?.modified()?.elapsed().unwrap_or_default().as_secs_f64();
        println!("file {} at {:.1}s", entry.file_name().to_string_lossy(), clock.elapsed().as_secs_f64() - age);
    }
    Ok(())
}

//! Exercise both shipped binaries as an agent would. All media and settings
//! live under a fresh directory, and the child never inherits a provider key.
use anyhow::{ensure, Context, Result};
use openscreen_app::{avatar_store, narration_media, settings_store};
use openscreen_core::{
    document::{migrate_v2_project_to_axcut_document, AxcutAssetVideo, AxcutDocument},
    store::{next_unique_id, ProjectStore},
};
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};

struct Session {
    child: Child,
    out: BufReader<ChildStdout>,
}
impl Session {
    fn send(&mut self, req: Value) -> Result<Value> {
        writeln!(self.child.stdin.as_mut().context("missing stdin")?, "{req}")?;
        if req.get("id").is_none() {
            return Ok(Value::Null);
        }
        let mut line = String::new();
        ensure!(
            self.out.read_line(&mut line)? > 0,
            "server exited during {req}"
        );
        let resp: Value = serde_json::from_str(&line)?;
        assert_eq!(resp["id"], req["id"]);
        ensure!(resp.get("error").is_none(), "{resp}");
        Ok(resp["result"].clone())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let _ = self.child.wait();
    }
}

struct Fixture {
    sessions: RefCell<HashMap<(bool, bool), Session>>,
    root: PathBuf,
    config: PathBuf,
    store: ProjectStore,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        self.sessions.get_mut().clear();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new() -> Result<Self> {
        let root = std::env::temp_dir().join(next_unique_id("mcp-narration"));
        fs::create_dir(&root)?;
        let config = if cfg!(target_os = "macos") {
            root.join("Library/Application Support/OpenScreen")
        } else {
            root.join("OpenScreen")
        };
        let store = ProjectStore::new(root.join("projects"));
        let mut settings = settings_store::PersistedNativeSettings::default();
        settings.tts_audio_config.fal_voice_model = "elevenlabs-v4-turbo".into();
        settings_store::save_persisted_settings(&config, &settings)?;
        let mut doc = migrate_v2_project_to_axcut_document(
            &json!({"version":2, "videoPath":root.join("screen.mp4")}).to_string(),
            "p",
            "Narration",
            "2026-01-01T00:00:00Z",
        )?;
        doc.timeline.clips[0].timeline_end_sec = 4.;
        doc.timeline.clips[0].source_end_sec = Some(4.);
        doc.assets[0].duration_sec = Some(4.);
        doc.assets[0].video = Some(AxcutAssetVideo {
            width: 320,
            height: 240,
            fps: 25.,
            codec: "mpeg4".into(),
        });
        store.save_project(doc)?;
        Ok(Self {
            root,
            config,
            store,
            sessions: RefCell::default(),
        })
    }

    fn doc(&self) -> Result<AxcutDocument> {
        self.store.get_project("p")
    }

    fn plan(&self) -> Result<narration_media::Plan> {
        narration_media::plan(&narration_media::Inputs {
            doc: &self.doc()?,
            settings_dir: &self.config,
            avatar_profile: &avatar_store::load_avatar_profile(&self.config),
            audio: settings_store::load_persisted_settings(&self.config).tts_audio_config,
        })
    }

    fn rpc(&self, standalone: bool, edits: bool, request: Value) -> Result<Value> {
        let mut sessions = self.sessions.borrow_mut();
        if let Some(session) = sessions.get_mut(&(standalone, edits)) {
            return session.send(request);
        }
        let mut cmd = if standalone {
            Command::new(env!("CARGO_BIN_EXE_openscreen-mcp"))
        } else {
            let mut cli = Command::new(env!("CARGO_BIN_EXE_openscreen-cli"));
            cli.arg("mcp");
            cli
        };
        if edits {
            cmd.arg("--allow-edits");
        }
        let mut child = cmd
            .arg("--projects-dir")
            .arg(self.root.join("projects"))
            .env("HOME", &self.root)
            .env("APPDATA", &self.root)
            .env_remove("FAL_KEY")
            .env_remove("FAL_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let out = BufReader::new(child.stdout.take().context("missing stdout")?);
        let mut session = Session { child, out };
        let init =
            session.send(json!({"jsonrpc":"2.0","id":0,"method":"initialize","params":{}}))?;
        assert_eq!(init["serverInfo"]["name"], "openscreen-mcp");
        assert_eq!(init["serverInfo"]["version"], env!("CARGO_PKG_VERSION"));
        session.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))?;
        let result = session.send(request)?;
        sessions.insert((standalone, edits), session);
        Ok(result)
    }

    fn call_as(
        &self,
        edits: bool,
        name: &str,
        mut args: Value,
        expect_error: bool,
    ) -> Result<Value> {
        if name != "configureAvatar" {
            args["projectId"] = json!("p");
        }
        let result = self.rpc(
            name == "getNarration" || name == "generateNarration",
            edits,
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}
            }),
        )?;
        ensure!(result["isError"] == expect_error, "{name}: {result}");
        let text = result["content"][0]["text"]
            .as_str()
            .context("no response text")?;
        Ok(serde_json::from_str(text).unwrap_or_else(|_| json!(text)))
    }
    fn call(&self, name: &str, args: Value) -> Result<Value> {
        self.call_as(true, name, args, false)
    }
    fn edit(&self, edit: Value) -> Result<Value> {
        self.call("editNarration", json!({"edit":edit}))
    }
    fn checkpoint(&self) -> Result<()> {
        self.call("createCheckpoint", json!({}))?;
        // Checkpoints are local to the transport session.
        let other=self.rpc(true,true,json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"createCheckpoint","arguments":{"projectId":"p"}}
        }))?;
        assert_eq!(other["isError"], false);
        Ok(())
    }
}

#[test]
fn commands_roundtrip_through_both_stdio_entry_points() -> Result<()> {
    let f = Fixture::new()?;
    let list = f.rpc(
        true,
        false,
        json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
    )?;
    let tools = list["tools"].as_array().context("missing tools")?;
    for name in [
        "getNarration",
        "editNarration",
        "reviewNarration",
        "generateNarration",
    ] {
        assert!(tools.iter().any(|t| t["name"] == name), "{name}");
    }
    let before = f.call("getNarration", json!({}))?;
    assert_eq!(before["pieces"][0]["silence"], true);
    let args = json!({"expectedRevision":before["revision"],"edit":{
        "op":"write","mode":"overtype","target":{"start":0,"end":0},"text":"Été 🎬"
    }});
    assert_eq!(
        f.call_as(false, "editNarration", args.clone(), true)?["error"],
        "consent_required"
    );
    assert_eq!(
        f.call_as(true, "editNarration", args.clone(), true)?["error"],
        "checkpoint_required"
    );
    f.checkpoint()?;
    let first = f.call("editNarration", args.clone())?;
    assert_eq!(first["caret"], 5, "Unicode scalar offsets");
    assert!(f
        .call_as(true, "editNarration", args, true)?
        .to_string()
        .contains("changed"));
    assert_eq!(
        first["revision"],
        f.call("getNarration", json!({}))?["revision"]
    );
    let clip = first["pieces"][0]["clipId"].clone();
    assert_eq!(first["pieces"][0]["voiceRequested"], true);
    let duplicated = f.edit(json!({"op":"duplicate","clipId":clip}))?;
    let second = duplicated["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["clipId"] != clip && p["silence"] == false)
        .context("duplicate missing")?;
    let ambiguous = json!({"edits":[{"wordId":second["wordId"],"text":"Île"}]});
    let refusal = f.call_as(true, "updateCaptions", ambiguous, true)?;
    assert!(refusal.to_string().contains("clip"), "{refusal}");
    f.call(
        "updateCaptions",
        json!({"clipId":second["clipId"], "edits":[{"wordId":second["wordId"],"text":"Île"}]}),
    )?;
    let corrected = f.call("getNarration", json!({}))?;
    assert!(corrected["text"].as_str().unwrap().starts_with("Été"));
    assert!(corrected["text"].as_str().unwrap().contains("Île"));
    let target = json!({"start":second["start"],"end":second["end"]});
    let marked = f.edit(json!({"op":"setMedia","target":target,"voice":false,"camera":true}))?;
    let words = marked["pieces"].as_array().unwrap();
    let changed = words
        .iter()
        .find(|p| p["start"] == target["start"])
        .unwrap();
    assert_eq!(changed["voiceRequested"], false);
    assert_eq!(changed["cameraRequested"], true);
    assert_eq!(words[0]["voiceRequested"], true);
    assert_eq!(words[0]["cameraRequested"], false);
    let cut = f.edit(json!({"op":"cut","target":target}))?;
    let mark = &cut["cuts"][0];
    assert_eq!(mark["clipId"], second["clipId"]);
    let restored = f.edit(
        json!({"op":"restore","layer":"cut","clipId":mark["clipId"],"sourceSec":mark["sourceSec"]}),
    )?;
    assert_eq!(restored["cuts"], json!([]));
    assert_eq!(restored["text"], marked["text"]);
    let erased = f.edit(json!({"op":"erase","target":target}))?;
    assert_ne!(erased["text"], restored["text"]);
    assert_eq!(f.doc()?.timeline.clips.last().unwrap().timeline_end_sec, 8.);
    let invalid = f.call_as(
        true,
        "editNarration",
        json!({"edit":{"op":"erase","target":{"start":0,"end":99999}}}),
        true,
    )?;
    assert!(invalid.to_string().contains("outside"));
    assert_eq!(
        f.call("getNarration", json!({}))?["revision"],
        erased["revision"]
    );
    Ok(())
}

#[test]
fn camera_marker_restores_a_whole_passage_only_on_the_selected_duplicate() -> Result<()> {
    use openscreen_core::{camera::CameraPassage, document::AxcutCameraTrack};
    let f = Fixture::new()?;
    let mut doc = f.doc()?;
    let clip = doc.timeline.clips[0].id.clone();
    let mut camera = AxcutCameraTrack {
        source_path: "filmed.mp4".into(),
        visible: true,
        ..Default::default()
    };
    camera.apply_camera_passages(
        0.0..4.0,
        vec![CameraPassage {
            // The camera marker starts in a pause before all three words.
            span: 0.25..3.25,
            path: "replacement.mp4".into(),
            offset_ms: 0,
        }],
        320,
        240,
    );
    doc.assets[0].camera_track = Some(camera);
    f.store.save_project(doc)?;
    f.checkpoint()?;
    let wav = f.root.join("speech.wav");
    avatar_store::write_silent_pcm16_wav(&wav, 2.0, 48000)?;
    f.edit(json!({
        "op":"take","atSec":0.5,"durationSec":2.0,"mode":"overtype","voicePath":wav,"text":"One two three"
    }))?;
    let view = f.edit(json!({"op":"duplicate","clipId":clip}))?;
    let markers = view["cameraPassages"]
        .as_array()
        .context("Missing camera markers")?;
    assert_eq!(markers.len(), 2, "{view}");
    assert_eq!(markers[0]["clipId"], clip);
    assert_eq!(markers[0]["startSec"], 0.25);
    let other = &markers[1];
    assert_ne!(other["clipId"], clip);
    assert_eq!(other["sourceSec"], 0.25);
    assert_eq!(other["startSec"], 4.25);
    assert_eq!(other["endSec"], 7.25);
    let restore = json!({"op":"restore","layer":"camera","clipId":other["clipId"],"sourceSec":other["sourceSec"]});
    let result = f.edit(restore.clone())?;
    assert_eq!(result["cameraPassages"], json!([markers[0]]));
    assert_ne!(view["revision"], result["revision"]);
    assert_eq!(view["text"], result["text"]);
    let saved = f.doc()?;
    for (i, expected) in ["replacement.mp4", "filmed.mp4"].iter().enumerate() {
        let id = &saved.timeline.clips[i].asset_id;
        let camera = saved
            .assets
            .iter()
            .find(|a| &a.id == id)
            .and_then(|a| a.camera_track.as_ref())
            .context("Camera was dropped")?;
        for t in [0.25, 0.75, 1.5, 2.25, 3.2] {
            assert_eq!(camera.camera_at(t).unwrap().path, *expected);
        }
        assert_eq!(camera.camera_at(3.5).unwrap().path, "filmed.mp4");
    }
    let stale = f.call_as(true, "editNarration", json!({"edit":restore}), true)?;
    assert!(stale.to_string().contains("No generated camera"));
    assert_eq!(f.doc()?, saved);
    Ok(())
}

#[test]
fn recorded_take_can_keep_voice_or_only_the_supplied_text() -> Result<()> {
    let f = Fixture::new()?;
    f.checkpoint()?;
    let wav = f.root.join("recording.wav");
    avatar_store::write_silent_pcm16_wav(&wav, 1.0, 48000)?;
    let before = f.doc()?;
    let mismatch = f.call_as(true, "editNarration", json!({
        "edit": {"op":"take","atSec":0.0,"durationSec":0.5,"mode":"overtype","voicePath":wav,"text":"Voice"}
    }), true)?;
    assert!(mismatch.to_string().contains("durationSec"), "{mismatch}");
    assert_eq!(f.doc()?, before);
    let voice = f.edit(json!({
        "op":"take","atSec":0.0,"durationSec":1.0,"mode":"overtype","voicePath":wav,"text":"Voice"
    }))?;
    assert_eq!(voice["pieces"][0]["hasVoice"], true, "{voice}");
    assert_eq!(voice["pieces"][0]["voiceRequested"], false);
    let text = f.edit(json!({
        "op":"take","atSec":1.0,"durationSec":1.0,"mode":"overtype","text":"Text"
    }))?;
    let words: Vec<_> = text["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["silence"] == false)
        .collect();
    assert_eq!(words.len(), 2, "{text}");
    assert_eq!(words[0]["hasVoice"], true);
    assert_eq!(words[1]["voiceRequested"], true);
    assert_eq!(f.doc()?.timeline.clips[0].timeline_end_sec, 4.);
    Ok(())
}

fn ffmpeg(exe: &Path, args: &[&str], path: &Path) -> Result<()> {
    let output = Command::new(exe)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin"])
        .args(args)
        .arg(path)
        .output()?;
    ensure!(
        output.status.success(),
        "ffmpeg failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn preview_then_extend_overtype_after_a_pause_in_one_transaction() -> Result<()> {
    let Some(exe) = settings_store::find_ffmpeg_binary() else {
        eprintln!("FFmpeg missing, skipping headless extension integration");
        return Ok(());
    };
    let f = Fixture::new()?;
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=25:duration=4",
            "-c:v",
            "mpeg4",
        ],
        &f.root.join("screen.mp4"),
    )?;
    let mut doc = f.doc()?;
    let id = doc.timeline.clips[0].id.clone();
    let next = openscreen_core::narration_clips::duplicate_clip(&mut doc, &id)?;
    let saved = f.store.save_project(doc)?;
    let view = f.call("getNarration", json!({}))?;
    let gap = view["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["silence"] == true && p["startSec"] == 2.)
        .context("2s pause missing")?;
    let mut args = json!({
        "preview": true, "expectedRevision":view["revision"],
        "edit":{"op":"write","mode":"overtype","target":{"start":gap["start"],"end":gap["start"]},
                "text":"One two three four five six seven eight"}
    });
    let draft = f.call_as(false, "editNarration", args.clone(), false)?;
    assert_eq!(draft["revision"], view["revision"]);
    assert_eq!(draft["rawDurationSec"], 8.);
    let missing = draft["shortageSec"].as_f64().context("missing shortage")?;
    ensure!((missing - 1.2).abs() < 0.001, "{draft}");
    args["edit"]["extendIfNeeded"] = json!(true);
    let stretched = f.call_as(false, "editNarration", args.clone(), false)?;
    assert_eq!(stretched["revision"], view["revision"]);
    assert_eq!(stretched["shortageSec"], 0.);
    assert!((stretched["extendedBySec"].as_f64().unwrap() - missing).abs() < 0.001);
    assert_eq!(f.doc()?, saved);
    // A real write still needs a checkpoint and must use the same source revision.
    f.checkpoint()?;
    args["preview"] = json!(false);
    let applied = f.call("editNarration", args.clone())?;
    assert_eq!(applied["text"], stretched["text"]);
    assert_eq!(applied["shortageSec"], 0.);
    assert_eq!(applied["extendedBySec"], stretched["extendedBySec"]);
    let after = f.doc()?;
    assert_eq!(after.timeline.clips.len(), 3);
    let [first, hold, copy] = after.timeline.clips.as_slice() else {
        unreachable!()
    };
    assert_eq!(first.timeline_end_sec, 4.);
    assert_eq!(hold.timeline_start_sec, 4.);
    assert!(hold.inserted_speech.is_some());
    let file = &after
        .assets
        .iter()
        .find(|a| a.id == hold.asset_id)
        .unwrap()
        .original_path;
    ensure!(fs::metadata(file)?.len() > 44, "missing freeze frame");
    assert_eq!(copy.id, next);
    assert!((copy.timeline_start_sec - 4. - missing).abs() < 0.001);
    let text: Vec<_> = after
        .timeline
        .clips
        .iter()
        .flat_map(|clip| {
            after
                .transcripts
                .iter()
                .filter(move |t| t.asset_id == clip.asset_id)
                .flat_map(|tr| tr.words.iter().map(|w| w.text.as_str()))
        })
        .collect();
    assert_eq!(text.join(" "), args["edit"]["text"].as_str().unwrap());
    assert_eq!(applied["pieces"][0]["silence"], true);
    assert_eq!(applied["pieces"][1]["silence"], true);
    let conflicts = f.call_as(true, "editNarration", args, true)?;
    assert!(conflicts.to_string().contains("changed"));
    assert_eq!(f.doc()?, after);
    f.call("restoreCheckpoint", json!({}))?;
    assert_eq!(f.doc()?.timeline, saved.timeline);
    Ok(())
}

#[test]
fn legacy_project_duration_is_resolved_for_cli_and_mcp_without_rewriting_the_input() -> Result<()> {
    let Some(exe) = settings_store::find_ffmpeg_binary() else {
        eprintln!("FFmpeg missing, skipping legacy media integration");
        return Ok(());
    };
    let f = Fixture::new()?;
    let screen = f.root.join("screen.mp4");
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=25:duration=2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:v",
            "mpeg4",
            "-c:a",
            "aac",
        ],
        &screen,
    )?;
    // Shape of the v2 import fixture shipped in OpenScreen 2.5.0.
    let original = json!({
        "version":2,
        "media":{"screenVideoPath":screen},
        "editor":{
            "zoomRegions":[{"id":"z1","startMs":500,"endMs":1000,"depth":2,"focus":{"cx":0.5,"cy":0.5}}],
            "trimRegions":[], "annotationRegions":[], "speedRegions":[], "cameraFullscreenRegions":[]
        }
    }).to_string();
    let input = f.root.join("legacy.json");
    let output = f.root.join("legacy.openscreen");
    fs::write(&input, &original)?;
    let cli = env!("CARGO_BIN_EXE_openscreen-cli");
    let migrate = |dest: &Path| {
        Command::new(cli)
            .arg("migrate")
            .arg(&input)
            .arg("--out")
            .arg(dest)
            .output()
    };
    assert!(!migrate(&input)?.status.success());
    let migrated = migrate(&output)?;
    ensure!(
        migrated.status.success(),
        "{}",
        String::from_utf8_lossy(&migrated.stderr)
    );
    assert_eq!(fs::read_to_string(&input)?, original);
    let mut resolved: AxcutDocument = serde_json::from_slice(&fs::read(&output)?)?;
    assert_eq!(resolved.assets[0].duration_sec, Some(2.));
    assert_eq!(
        resolved.assets[0].audio.as_ref().unwrap().sample_rate,
        48000
    );
    assert_eq!(resolved.assets[0].video.as_ref().unwrap().width, 320);
    assert_eq!(resolved.timeline.clips[0].timeline_end_sec, 2.);
    assert_eq!(resolved.zoom_ranges[0].clip_id.as_deref(), Some("clip_1"));
    assert_eq!(resolved.zoom_ranges[0].source_start_sec, Some(0.5));
    resolved.timeline.clips[0].timeline_end_sec = 1.0;
    resolved.timeline.clips[0].source_end_sec = Some(1.0);
    openscreen_app::media_probe::resolve_legacy_duration(&mut resolved);
    assert_eq!(resolved.timeline.clips[0].timeline_end_sec, 1.);
    // Simulate an existing project saved before the CLI resolved media.
    let placeholder =
        migrate_v2_project_to_axcut_document(&original, "p", "Legacy", "2026-01-01T00:00:00Z")?;
    assert_eq!(placeholder.timeline.clips[0].timeline_end_sec, 0.);
    let saved = f.store.save_project(placeholder)?;
    let summary = f.call("getProjectSummary", json!({}))?;
    assert_eq!(summary["assets"][0]["durationSec"], 2.);
    let view = f.call("getNarration", json!({}))?;
    assert_eq!(
        view["pieces"].as_array().unwrap().last().unwrap()["endSec"],
        2.
    );
    #[cfg(feature = "compositor-bridge")]
    {
        let report = f.call(
            "exportVideo",
            json!({
                "outputPath":f.root.join("mcp.mp4"),"width":320,"height":240,"fps":25
            }),
        )?;
        assert_eq!(report["frames"], 50);
        let export = Command::new(cli)
            .arg("export")
            .arg(&output)
            .arg("--out")
            .arg(f.root.join("cli.mp4"))
            .args(["--width", "320", "--height", "240", "--fps", "25"])
            .output()?;
        ensure!(
            export.status.success(),
            "{}",
            String::from_utf8_lossy(&export.stderr)
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&export.stdout)?["frames"],
            50
        );
    }
    assert_eq!(f.doc()?, saved);
    f.checkpoint()?;
    f.edit(json!({"op":"write","mode":"overtype","target":{"start":0,"end":0},"text":"Hello"}))?;
    assert_eq!(f.doc()?.timeline.clips[0].timeline_end_sec, 2.);
    f.call("restoreCheckpoint", json!({}))?;
    assert_eq!(f.doc()?.timeline.clips[0].timeline_end_sec, 0.);
    Ok(())
}

#[test]
fn headless_insertion_and_cached_voice_camera_render_real_media() -> Result<()> {
    let Some(exe) = settings_store::find_ffmpeg_binary() else {
        eprintln!("FFmpeg missing, skipping headless media integration");
        return Ok(());
    };
    let f = Fixture::new()?;
    f.checkpoint()?;
    let video = f.root.join("screen.mp4");
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=25:duration=4",
            "-c:v",
            "mpeg4",
        ],
        &video,
    )?;
    let bad = f.call_as(true, "configureAvatar", json!({"openStudio":true}), true)?;
    assert!(bad.to_string().contains("headless"), "{bad}");
    let status = f.call("configureAvatar", json!({"videoSamplePath":video}))?;
    assert_eq!(status["status"]["ready"], true);
    let view = f.edit(
        json!({"op":"write","mode":"insert","target":{"start":0,"end":0},"text":"Bienvenue"}),
    )?;
    let doc = f.doc()?;
    let hold = &doc.timeline.clips[0];
    assert!(hold.inserted_speech.is_some());
    let file = &doc
        .assets
        .iter()
        .find(|a| a.id == hold.asset_id)
        .unwrap()
        .original_path;
    assert!(fs::metadata(file)?.len() > 44);
    f.edit(json!({"op":"fill","voice":true,"camera":true}))?;
    let before_refusal = f.doc()?;
    let billable = f.call("reviewNarration", json!({}))?;
    assert_eq!(billable["voiceRequests"], 1, "{billable}");
    assert_eq!(billable["cameraRequests"], 1);
    assert_eq!(billable["ready"], false, "child has no API key");
    let refusal = f.call_as(true, "generateNarration", json!({}), true)?;
    assert!(refusal.to_string().contains("approval"), "{refusal}");
    let no_key = f.call_as(
        true,
        "generateNarration",
        json!({"allowPaid":true,"reviewId":billable["reviewId"]}),
        true,
    )?;
    assert!(no_key.to_string().contains("fal.ai"));
    assert_eq!(f.doc()?, before_refusal);
    let plan = f.plan()?;
    fs::create_dir_all(&plan.dir)?;
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=660:duration=0.5",
            "-ar",
            "48000",
        ],
        &plan.voices[0].raw,
    )?;
    let shot = &plan.cameras[0].frames[0];
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            &format!(
                "color=c=blue:rate=25:size=320x240:duration={}",
                shot.duration
            ),
            "-c:v",
            "mpeg4",
        ],
        &shot.file,
    )?;
    let stale = f.call_as(
        true,
        "generateNarration",
        json!({"allowPaid":true,"reviewId":billable["reviewId"]}),
        true,
    )?;
    assert!(stale.to_string().contains("changed"));
    let free = f.call("reviewNarration", json!({}))?;
    assert_eq!(free["ready"], true, "{free}");
    assert_eq!(free["paid"], false);
    let render = f.call("generateNarration", json!({"reviewId":free["reviewId"]}))?;
    assert_eq!(render["voicePassages"], 1);
    assert_eq!(render["cameraClips"], 1);
    assert!(plan.voices[0].fitted.is_file());
    assert!(plan.cameras[0].output.is_file());
    let after = f.call("getNarration", json!({}))?;
    assert_eq!(after["pieces"][0]["generatedVoice"], true);
    assert_eq!(after["pieces"][0]["hasCamera"], true);
    assert_eq!(after["cameraPassages"][0]["clipId"], hold.id);
    assert_eq!(after["text"], view["text"]);
    assert_eq!(f.call("reviewNarration", json!({}))?["empty"], true);
    let target = json!({"start":view["pieces"][0]["start"],"end":view["pieces"][0]["end"]});
    f.edit(json!({"op":"setMedia","target":target,"camera":true}))?;
    let camera_only = f.call("reviewNarration", json!({}))?;
    assert_eq!(camera_only["voiceRequests"], 0);
    assert_eq!(camera_only["camera"].as_array().unwrap().len(), 1);
    assert_eq!(camera_only["paid"], false, "{camera_only}");
    // Cancelling in the desktop progress callback at the last possible
    // moment must leave the document untouched and the free retry usable.
    {
        use openscreen_app::{
            mcp_runtime::narration_backend,
            narration_generate::{Task, Update},
        };
        use std::sync::atomic::{AtomicBool, Ordering};
        let backend = narration_backend(f.config.clone(), None);
        let mut scratch = f.doc()?;
        let cancel = AtomicBool::new(false);
        let events = RefCell::new(Vec::new());
        let aborted = backend.generate_narration_with_progress(
            &mut scratch,
            false,
            camera_only["reviewId"].as_str(),
            &cancel,
            |update| {
                events.borrow_mut().push(update);
                if matches!(update, Update::Task(Task::Apply, _, _)) {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        );
        assert!(
            aborted.is_err() && cancel.load(Ordering::Relaxed),
            "{aborted:?}"
        );
        assert_eq!(
            events.borrow().first(),
            Some(&Update::Task(Task::Check, 0, 1))
        );
        assert_eq!(scratch, f.doc()?);
    }
    f.call("generateNarration", json!({}))?;
    #[cfg(feature = "compositor-bridge")]
    check_export(&f, &exe)?;
    let remove_camera =
        f.edit(json!({"op":"restore","layer":"camera","clipId":hold.id,"sourceSec":0.0}))?;
    assert_eq!(remove_camera["pieces"][0]["hasCamera"], false);
    assert_eq!(remove_camera["cameraPassages"], json!([]));
    assert_eq!(remove_camera["pieces"][0]["generatedVoice"], true);
    let remove_voice =
        f.edit(json!({"op":"restore","layer":"voice","clipId":hold.id,"sourceSec":0.0}))?;
    assert_eq!(remove_voice["pieces"][0]["generatedVoice"], false);
    assert_eq!(remove_voice["text"], view["text"]);
    assert_eq!(f.doc()?.timeline.clips.len(), 2);
    Ok(())
}

#[cfg(feature = "compositor-bridge")]
fn check_export(f: &Fixture, exe: &Path) -> Result<()> {
    let path = f.root.join("out.mp4");
    let args = json!({"outputPath":path,"width":320,"height":240,"fps":25});
    assert_eq!(
        f.call_as(false, "exportVideo", args.clone(), true)?["error"],
        "consent_required"
    );
    let report = f.call("exportVideo", args.clone())?;
    assert_eq!(report["fps"], 25);
    let elapsed = report["wallSec"].as_f64().context("missing export timer")?;
    let throughput = report["throughputFps"]
        .as_f64()
        .context("missing encoder throughput")?;
    ensure!(
        throughput > 0.
            && (elapsed * throughput - report["frames"].as_f64().unwrap()).abs() < 0.001,
        "{report}"
    );
    let duration = f.doc()?.timeline.clips.last().unwrap().timeline_end_sec;
    ensure!(
        (report["durationSec"].as_f64().unwrap() - duration).abs() < 0.1,
        "duration: {report}"
    );
    let rendered = fs::read(&path)?;
    assert_eq!(report["bytes"].as_u64(), Some(rendered.len() as u64));
    let err = f.call_as(true, "exportVideo", args, true)?;
    assert!(err.to_string().contains("destination"), "{err}");
    assert_eq!(rendered, fs::read(&path)?);
    let decode = |args: &[&str]| -> Result<Vec<u8>> {
        let out = Command::new(exe)
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
            .arg(&path)
            .args(args)
            .arg("pipe:1")
            .output()?;
        ensure!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(out.stdout)
    };
    let frames = decode(&[
        "-map", "0:v:0", "-s", "2x2", "-pix_fmt", "rgb24", "-f", "rawvideo",
    ])?;
    let seconds = frames.len() as f64 / 12. / 25.;
    ensure!(
        (seconds - duration).abs() < 0.1,
        "Expected {duration} s, decoded {seconds} s"
    );
    // The test camera is solid blue in the lower right for 400 ms. It
    // must not leak into the main clip that starts at frame 10.
    let pip = decode(&[
        "-map",
        "0:v:0",
        "-vf",
        "scale=320:240,crop=4:4:286:206",
        "-pix_fmt",
        "rgb24",
        "-f",
        "rawvideo",
    ])?;
    let pixels = pip.as_chunks::<48>().0;
    let is_blue = |rgb: &[u8; 48]| rgb[2] > 175 && rgb[0] < 75 && rgb[1] < 75;
    ensure!(
        is_blue(&pixels[5]) && !is_blue(&pixels[15]),
        "Incorrect camera boundary"
    );
    let audio = decode(&["-map", "0:a:0", "-ac", "1", "-ar", "16000", "-f", "s16le"])?;
    let samples = audio.as_chunks::<2>().0;
    let peak = |chunk: &[[u8; 2]]| {
        chunk
            .iter()
            .map(|s| i16::from_le_bytes(*s).unsigned_abs())
            .max()
            .unwrap_or_default()
    };
    ensure!(
        samples.len() > 16000,
        "Unexpectedly short audio, {} samples",
        samples.len()
    );
    ensure!(
        peak(&samples[..3200]) > 200,
        "Rendered voice missing at the start of the hold"
    );
    ensure!(
        peak(&samples[16000..]) < 100,
        "The generated voice overlapped silent footage"
    );
    if let Some(dir) = std::env::var_os("OPENSCREEN_MCP_ARTIFACTS") {
        let dir = PathBuf::from(dir);
        fs::create_dir_all(&dir)?;
        fs::copy(path, dir.join("mcp-insert-export.mp4"))?;
        fs::write(
            dir.join("mcp-export.json"),
            serde_json::to_string_pretty(&report)?,
        )?;
    }
    Ok(())
}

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

// The same harness can run on a clean desktop against an extracted
// package. Never fall back to a build-tree binary when a path was given.
fn executable(built: &str) -> Result<PathBuf> {
    let path = Path::new(built);
    let Some(dir) = std::env::var_os("OPENSCREEN_MCP_BIN_DIR") else {
        return Ok(path.to_owned());
    };
    let dir = PathBuf::from(dir);
    ensure!(dir.is_absolute(), "OPENSCREEN_MCP_BIN_DIR must be absolute");
    let exe = dir.join(path.file_name().context("missing executable name")?);
    ensure!(exe.is_file(), "missing packaged tool {}", exe.display());
    Ok(exe)
}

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
            Command::new(executable(env!("CARGO_BIN_EXE_openscreen-mcp"))?)
        } else {
            let mut cli = Command::new(executable(env!("CARGO_BIN_EXE_openscreen-cli"))?);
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
        if !matches!(name, "configureAvatar" | "createProject" | "transcribeFile")
            && args.get("projectId").is_none()
        {
            args["projectId"] = json!("p");
        }
        let result = self.rpc(
            matches!(
                name,
                "getNarration" | "generateNarration" | "exportCaptions"
            ),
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
fn read_only_rejects_chargeable_media_before_checking_the_avatar_or_provider() -> Result<()> {
    let f = Fixture::new()?;
    let original = serde_json::to_value(f.doc()?)?;
    for standalone in [true, false] {
        let list = f.rpc(
            standalone,
            false,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        )?;
        let tools = list["tools"].as_array().context("missing tools")?;
        for (name, args) in [
            ("ensureAvatarIdleLoop", json!({})),
            (
                "generateAvatarClip",
                json!({"projectId":"p","script":"hello"}),
            ),
            (
                "generateAvatarTimeline",
                json!({"projectId":"p","segments":[{"startSec":0,"text":"hello"}]}),
            ),
            (
                "insertTranscriptSpeech",
                json!({"projectId":"p","text":"hello"}),
            ),
            (
                "generateNarration",
                json!({"projectId":"p","allowPaid":true,"reviewId":"no-approval"}),
            ),
            (
                "reviewNarration",
                json!({"projectId":"p","avatarReference":{"videoSamplePath":"never-read.mp4"}}),
            ),
            (
                "generateTranscriptVoice",
                json!({"projectId":"p","text":"hello"}),
            ),
            ("configureAvatar", json!({"clear":true})),
            (
                "switchClipCameraSource",
                json!({"projectId":"p","source":"avatar"}),
            ),
        ] {
            let result = f.rpc(
                standalone,
                false,
                json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":name,"arguments":args}}),
            )?;
            assert_eq!(result["isError"], true, "{name}: {result}");
            let refusal: Value = serde_json::from_str(
                result["content"][0]["text"]
                    .as_str()
                    .context("no refusal")?,
            )?;
            assert_eq!(refusal["error"], "consent_required", "{name}: {result}");
            let tool = tools
                .iter()
                .find(|t| t["name"] == name)
                .context("missing tool")?;
            if matches!(
                name,
                "ensureAvatarIdleLoop"
                    | "generateAvatarClip"
                    | "generateAvatarTimeline"
                    | "insertTranscriptSpeech"
            ) {
                assert_eq!(tool["annotations"]["openWorldHint"], true);
                let text = tool["description"].as_str().context("description")?;
                assert!(
                    text.contains("charge fal.ai immediately")
                        && text.contains("explicit user approval")
                        && text.contains("reviewNarration"),
                    "{name}: {text}"
                );
            }
        }
        assert_eq!(serde_json::to_value(f.doc()?)?, original);
    }
    Ok(())
}

#[test]
fn subtitle_files_follow_the_edited_playback_clock() -> Result<()> {
    use openscreen_core::document::{AxcutRange, AxcutTrimRange, RegionOrigin};

    let f = Fixture::new()?;
    f.checkpoint()?;
    f.edit(json!({
        "op":"take","atSec":0.5,"durationSec":1.0,
        "mode":"overtype","text":"Bonjour"
    }))?;
    let first = f.doc()?.timeline.clips[0].clone();
    f.edit(json!({"op":"duplicate","clipId":first.id}))?;

    // A desktop project with a one-second interval cut out of the first
    // occurrence and a 2× speed region across that occurrence only.
    let mut doc = f.doc()?;
    doc.timeline.trim_ranges.push(AxcutTrimRange {
        id: "gap".into(),
        asset_id: first.asset_id,
        clip_id: Some(first.id),
        start_sec: 2.,
        end_sec: 3.,
        reason: "cut".into(),
        origin: RegionOrigin::User,
    });
    doc.timeline.speed_ranges.push(AxcutRange {
        start_sec: 0.,
        end_sec: 4.,
        reason: "2.00×".into(),
    });
    let saved = f.store.save_project(doc)?;
    for (standalone, ext) in [(true, "srt"), (false, "vtt")] {
        let path = f.root.join(format!("clock.{ext}"));
        let result = f.rpc(
            standalone,
            true,
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"exportCaptions","arguments":{"projectId":"p","outputPath":path}}
            }),
        )?;
        assert_eq!(result["isError"], false, "{result}");
        let text = fs::read_to_string(path)?.replace(',', ".");
        assert_eq!(text.matches("Bonjour").count(), 2);
        assert!(text.contains("00:00:00.250 --> 00:00:00.750"), "{text}");
        assert!(text.contains("00:00:02.000 --> 00:00:03.000"), "{text}");
        assert_eq!(saved, f.doc()?);
    }
    Ok(())
}

#[test]
fn legacy_voiceover_captions_keep_the_take_clock_when_recording_is_muted() -> Result<()> {
    let f = Fixture::new()?;
    let mut doc = f.doc()?;
    doc.legacy_editor = Some(json!({
        "recordingMuted":true, "captions":{"captionLane":"voiceover","enabled":true},
        "speedRegions":[{"startMs":0,"endMs":2000,"speed":2}]
    }));
    doc.assets.push(serde_json::from_value(json!({
        "id":"a","label":"Original take","kind":"audio",
        "originalPath":f.root.join("legacy.wav"),"durationSec":4
    }))?);
    doc.audio_tracks = serde_json::from_value(json!([{
        "id":"t","assetId":"a","startMs":0,"endMs":4000,"kind":"voiceover","offsetMs":500
    }]))?;
    doc.transcripts = serde_json::from_value(json!([{
        "assetId":"a","language":"fr","segments":[],
        "words":[{"id":"w","segmentId":"s","text":"Ancienne","startSec":1.25,"endSec":2.25,"source":"asr"}]
    }]))?;
    let saved = f.store.save_project(doc)?;
    for (standalone, ext) in [(true, "srt"), (false, "vtt")] {
        let path = f.root.join(format!("take.{ext}"));
        let result = f.rpc(
            standalone,
            true,
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"exportCaptions","arguments":{"projectId":"p","outputPath":path}}
            }),
        )?;
        assert_eq!(result["isError"], false, "{result}");
        let text = fs::read_to_string(path)?.replace(',', ".");
        assert!(text.contains("00:00:00.750 --> 00:00:01.750\nAncienne"), "{text}");
        assert_eq!(saved, f.doc()?);
    }
    Ok(())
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
        "createProject",
        "importRecording",
        "transcribeFile",
        "transcribeClip",
        "getCaptionSettings",
        "setCaptionSettings",
        "exportCaptions",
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
fn whitespace_keeps_its_anchor_without_scheduling_speech_or_camera() -> Result<()> {
    let f = Fixture::new()?;
    f.checkpoint()?;
    let draft = f.edit(json!({
        "op":"write", "mode":"overtype", "target":{"start":0,"end":0}, "text":" \n"
    }))?;
    let first = &draft["pieces"][0];
    assert!(first["wordId"].is_string());
    assert_eq!(first["start"], 0);
    assert_eq!(first["end"], 2);
    assert_eq!(first["voiceRequested"], false);
    assert_eq!(first["cameraRequested"], false);
    assert_eq!(draft["requests"], json!([]));
    let filled = f.edit(json!({"op":"fill", "voice":true, "camera":true}))?;
    assert_eq!(filled["requests"], json!([]));
    let reopened = f.call("getNarration", json!({}))?;
    assert_eq!(reopened["pieces"], draft["pieces"]);
    assert_eq!(reopened["text"], draft["text"]);
    assert_eq!(f.call("reviewNarration", json!({}))?["empty"], true);
    let spoken = f.edit(json!({
        "op":"write", "mode":"overtype", "target":{"start":0,"end":2}, "text":"Hello"
    }))?;
    assert_eq!(spoken["requests"][0]["voice"], true);
    assert_eq!(spoken["requests"][0]["text"], "Hello");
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
            voice: None,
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

// A developer running the library tests may have no FFmpeg SDK. A release
// or packaged-binary run must fail instead of reporting untested media as OK.
fn test_ffmpeg() -> Result<Option<PathBuf>> {
    let exe = settings_store::find_ffmpeg_binary();
    if exe.is_none() {
        ensure!(
            !cfg!(feature = "compositor-bridge")
                && std::env::var_os("OPENSCREEN_MCP_BIN_DIR").is_none(),
            "FFmpeg is required for release and packaged narration tests"
        );
        eprintln!("FFmpeg missing, skipping local media integration");
    }
    Ok(exe)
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
    let Some(exe) = test_ffmpeg()? else {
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
    let Some(exe) = test_ffmpeg()? else {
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
    let cli = executable(env!("CARGO_BIN_EXE_openscreen-cli"))?;
    let migrate = |dest: &Path| {
        Command::new(&cli)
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
        let list = f.rpc(
            true,
            true,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        )?;
        let export = list["tools"]
            .as_array()
            .context("missing tools")?
            .iter()
            .find(|tool| tool["name"] == "exportVideo")
            .context("missing exportVideo")?;
        for side in ["width", "height"] {
            let schema = &export["inputSchema"]["properties"][side];
            assert_eq!(schema["minimum"], 180);
            assert_eq!(schema["maximum"], 8192);
        }
        let invalid = f.root.join("invalid.mp4");
        for (width, height) in [(179, 320), (320, 179), (8193, 320), (320, 8193)] {
            let error = f.call_as(
                true,
                "exportVideo",
                json!({"outputPath":invalid,"width":width,"height":height}),
                true,
            )?;
            assert!(
                error.to_string().contains("Invalid export dimensions"),
                "{error}"
            );
            assert!(!invalid.exists());
        }
        let report = f.call(
            "exportVideo",
            json!({
                "outputPath":f.root.join("mcp.mp4"),"width":320,"height":180,"fps":25
            }),
        )?;
        assert_eq!(report["frames"], 50);
        let export = Command::new(&cli)
            .arg("export")
            .arg(&output)
            .arg("--out")
            .arg(f.root.join("cli.mp4"))
            .args(["--width", "180", "--height", "320", "--fps", "25"])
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
        for (name, size) in [("mcp.mp4", (320, 180)), ("cli.mp4", (180, 320))] {
            let path = f.root.join(name);
            let video = openscreen_app::media_probe::probe_media_metadata(&path)
                .context("missing export metadata")?;
            assert_eq!((video.width, video.height), size, "{name}");
            check_screen_content(&exe, &path, 50, 0)?;
        }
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
    let Some(exe) = test_ffmpeg()? else {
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

/// A decoder failure can yield a well-formed MP4 with the correct duration,
/// audio and webcam overlay, followed by black video. Sample the center of the
/// actual screen (away from the wallpaper and camera) on *every* decoded frame.
#[cfg(feature = "compositor-bridge")]
fn check_screen_content(exe: &Path, path: &Path, frames: usize, hold: usize) -> Result<()> {
    let output = Command::new(exe)
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-map",
            "0:v:0",
            "-vf",
            "scale=320:240,crop=160:120:80:60,scale=32:24,format=rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .output()?;
    ensure!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    const PIXELS: usize = 32 * 24;
    let (screen, tail) = output.stdout.as_chunks::<{ PIXELS * 3 }>();
    ensure!(
        screen.len() == frames && tail.is_empty(),
        "{}: expected {frames} frames, decoded {}",
        path.display(),
        screen.len()
    );
    for (i, frame) in screen.iter().enumerate() {
        // testsrc2 fills the central half of the source with saturated bars,
        // even at peak zoom. Leave headroom for codec / colour-space differences.
        let colorful = frame
            .as_chunks::<3>()
            .0
            .iter()
            .filter(|[r, g, b]| r.max(g).max(b) - r.min(g).min(b) > 60)
            .count();
        ensure!(
            colorful > PIXELS / 10,
            "{}: missing screen content at frame {i} ({} s), {colorful}/{PIXELS} colored pixels",
            path.display(),
            i as f64 / 25.
        );
    }
    let moving = &screen[hold..];
    let change = |frame: &[u8; PIXELS * 3]| {
        frame
            .iter()
            .zip(&moving[0])
            .map(|(a, b)| a.abs_diff(*b) as usize)
            .sum::<usize>()
    };
    ensure!(
        moving[moving.len() / 2..]
            .iter()
            .any(|frame| change(frame) > PIXELS * 3 * 2),
        "{}: screen remained frozen after frame {hold}",
        path.display()
    );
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
    check_screen_content(exe, &path, (duration * 25.).round() as usize, 10)?;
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

#[test]
fn create_import_and_export_subtitles_without_overwriting_media() -> Result<()> {
    let Some(exe) = test_ffmpeg()? else {
        return Ok(());
    };
    let f = Fixture::new()?;
    let title = json!({"title":"Sous-titres V3"});
    assert_eq!(
        f.call_as(false, "createProject", title.clone(), true)?["error"],
        "consent_required"
    );
    let project = f.call("createProject", title)?;
    let id = project["projectId"].as_str().context("project ID")?;
    let video = f.root.join("import.mp4");
    let cam = f.root.join("cam.mp4");
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x240:rate=25:duration=2",
            "-c:v",
            "mpeg4",
        ],
        &video,
    )?;
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:size=160x90:rate=25:duration=2",
            "-c:v",
            "mpeg4",
        ],
        &cam,
    )?;
    let original = fs::read(&video)?;
    let args = json!({"projectId":id,"path":video,"cameraPath":cam});
    assert_eq!(
        f.call_as(true, "importRecording", args.clone(), true)?["error"],
        "checkpoint_required"
    );
    f.call("createCheckpoint", json!({"projectId":id}))?;
    let bad = json!({"projectId":id,"path":video,"cameraPath":f.root.join("missing.mp4")});
    f.call_as(true, "importRecording", bad, true)?;
    assert!(f.store.get_project(id)?.timeline.clips.is_empty());
    let first = f.call("importRecording", args)?;
    assert_eq!(first["hasAudio"], false);
    assert_eq!(first["hasCamera"], true);
    let voice = json!({"projectId":id,"clipId":first["clipId"]});
    let err = f.call_as(true, "transcribeClip", voice.clone(), true)?;
    assert!(err.to_string().contains("No audio"), "{err}");
    f.call("importRecording", json!({"projectId":id,"path":video}))?;
    let doc = f.store.get_project(id)?;
    assert_eq!(doc.timeline.clips.len(), 2);
    assert_eq!(doc.timeline.clips[1].timeline_start_sec, 2.);
    assert_eq!(
        doc.project.primary_asset_id.as_deref(),
        first["assetId"].as_str()
    );
    assert_eq!(
        doc.assets[0].camera_track.as_ref().unwrap().width,
        Some(160)
    );
    assert!(doc.assets[1].camera_track.is_none());
    let output = f.root.join("captions.srt");
    let srt = json!({"projectId":id,"outputPath":output});
    f.call_as(true, "exportCaptions", srt.clone(), true)?;
    assert!(!output.exists());
    f.call("editNarration",json!({"projectId":id,"edit":{"op":"take","atSec":0.0,"durationSec":1.0,"mode":"overtype","text":"Bonjour le monde"}}))?;
    f.call("editNarration",json!({"projectId":id,"edit":{"op":"take","atSec":2.0,"durationSec":1.0,"mode":"overtype","text":"À bientôt"}}))?;
    let err = f.call_as(true, "transcribeClip", voice, true)?;
    assert!(
        err.to_string().contains("already has a transcript"),
        "{err}"
    );
    let prefs =
        json!({"projectId":id,"enabled":true,"style":"bold","anchorV":"top","maxWordsPerLine":6});
    assert_eq!(
        f.call_as(false, "setCaptionSettings", prefs.clone(), true)?["error"],
        "consent_required"
    );
    let state = f.call("setCaptionSettings", prefs)?;
    assert_eq!(state["style"], "bold");
    assert_eq!(state["settings"]["enabled"], true);
    assert_eq!(state["settings"]["anchorV"], "top");
    f.call_as(
        true,
        "setCaptionSettings",
        json!({"projectId":id,"language":"missing"}),
        true,
    )?;
    f.call_as(
        true,
        "setCaptionSettings",
        json!({"projectId":id,"fontSize":2}),
        true,
    )?;
    f.call_as(
        true,
        "setCaptionSettings",
        json!({"projectId":id,"backgroundColor":"#🎬ab"}),
        true,
    )?;
    assert_eq!(
        f.call_as(false, "getCaptionSettings", json!({"projectId":id}), false)?,
        state
    );
    assert_eq!(
        f.call_as(false, "exportCaptions", srt.clone(), true)?["error"],
        "consent_required"
    );
    f.call_as(
        true,
        "exportCaptions",
        json!({"projectId":id,"outputPath":video}),
        true,
    )?;
    let saved = f.call("exportCaptions", srt.clone())?;
    assert_eq!(saved["cueCount"], 2);
    let contents = fs::read_to_string(&output)?;
    assert!(
        contents.starts_with("1\n00:00:00,000 --> ")
            && contents.contains("Bonjour le monde")
            && contents.contains("00:00:02,000 --> ")
            && contents.contains("À bientôt"),
        "{contents}"
    );
    fs::write(&output, "keep me")?;
    f.call_as(true, "exportCaptions", srt, true)?;
    assert_eq!(fs::read_to_string(&output)?, "keep me");
    let vtt = f.root.join("captions.vtt");
    f.call(
        "setCaptionSettings",
        json!({"projectId":id,"enabled":false}),
    )?;
    f.call(
        "exportCaptions",
        json!({"projectId":id,"outputPath":vtt,"language":null}),
    )?;
    let contents = fs::read_to_string(vtt)?;
    assert!(
        contents.starts_with("WEBVTT\n\n00:00:00.000 --> ") && contents.contains("À bientôt"),
        "{contents}"
    );
    assert_eq!(fs::read(video)?, original);
    Ok(())
}

#[test]
#[ignore = "Requires a local Whisper model, whisper-stt-server, FFmpeg and an English speech video"]
fn local_whisper_recognizes_one_duplicate_and_exports_timed_words() -> Result<()> {
    let f = Fixture::new()?;
    let source = PathBuf::from(std::env::var("OPENSCREEN_MCP_STT_MEDIA")?);
    let model = PathBuf::from(std::env::var("OPENSCREEN_MCP_WHISPER_MODEL")?);
    let root = f.config.join("stt-models/whisper-ggml");
    fs::create_dir_all(&root)?;
    let installed = root.join(model.file_name().context("model name")?);
    if fs::hard_link(&model, &installed).is_err() {
        fs::copy(model, installed)?;
    }
    let project = f.call("createProject", json!({"title":"Whisper E2E"}))?;
    let id = project["projectId"].as_str().context("new project")?;
    f.call("createCheckpoint", json!({"projectId":id}))?;
    let first = f.call("importRecording", json!({"projectId":id,"path":source}))?;
    assert_eq!(first["hasAudio"], true);
    let duration = first["durationSec"].as_f64().context("duration")?;
    f.call(
        "editNarration",
        json!({"projectId":id,"edit":{"op":"duplicate","clipId":first["clipId"]}}),
    )?;
    let doc = f.store.get_project(id)?;
    let second = &doc.timeline.clips[1].id;
    let args = json!({"projectId":id,"clipId":second,"language":"en"});
    assert_eq!(
        f.call_as(false, "transcribeClip", args.clone(), true)?["error"],
        "consent_required"
    );
    let result = f.call("transcribeClip", args.clone())?;
    assert!(result["wordCount"].as_u64().unwrap_or(0) > 5, "{result}");
    let doc = f.store.get_project(id)?;
    assert!(doc.timeline.clips[0].word_refs.is_empty());
    assert_ne!(
        doc.timeline.clips[0].asset_id,
        doc.timeline.clips[1].asset_id
    );
    assert_eq!(
        doc.timeline.clips[1].word_refs.len() as u64,
        result["wordCount"].as_u64().unwrap()
    );
    assert_eq!(doc.transcripts.len(), 1);
    let sheet = f.call("getNarration", json!({"projectId":id}))?;
    let words = sheet["pieces"]
        .as_array()
        .context("pieces")?
        .iter()
        .filter(|piece| piece["silence"] == false)
        .collect::<Vec<_>>();
    assert!(
        !words.is_empty()
            && words.iter().all(|word| word["clipId"] == *second
                && word["startSec"].as_f64().unwrap_or_default() >= duration),
        "{sheet}"
    );
    let content = sheet["text"].as_str().context("text")?.to_lowercase();
    assert!(
        content.contains("screen") && content.contains("video"),
        "{content}"
    );
    f.call_as(true, "transcribeClip", args, true)?;
    let output = f.root.join("whisper.srt");
    let stats = f.call(
        "exportCaptions",
        json!({"projectId":id,"outputPath":output}),
    )?;
    let text = fs::read_to_string(&output)?;
    assert!(
        text.to_lowercase().contains("video") && text.contains(" --> "),
        "{text}"
    );
    if let Some(dir) = std::env::var_os("OPENSCREEN_MCP_ARTIFACTS") {
        let path = Path::new(&dir);
        fs::create_dir_all(path)?;
        fs::copy(&output, path.join("mcp-whisper.srt"))?;
    }
    let wave = f.root.join("audio.wav");
    let ff = settings_store::find_ffmpeg_binary().context("FFmpeg")?;
    ffmpeg(
        &ff,
        &[
            "-i",
            source.to_str().context("media path")?,
            "-vn",
            "-ar",
            "16000",
            "-ac",
            "1",
            "-c:a",
            "pcm_s16le",
        ],
        &wave,
    )?;
    let path = json!({"path":wave,"language":"en"});
    assert_eq!(
        f.call_as(false, "transcribeFile", path.clone(), true)?["error"],
        "consent_required"
    );
    let raw = f.call("transcribeFile", path)?;
    assert!(
        raw["text"]
            .as_str()
            .context("WAV text")?
            .to_lowercase()
            .contains("video"),
        "{raw}"
    );
    assert_eq!(
        raw["durationSec"],
        json!(settings_store::measure_wav_duration_sec(&fs::read(&wave)?))
    );
    let take=f.call("editNarration",json!({"projectId":id,"edit":{"op":"take","atSec":0.0,"durationSec":raw["durationSec"],"mode":"overtype","text":raw["text"],"voicePath":wave}}))?;
    assert!(take["pieces"]
        .as_array()
        .unwrap()
        .iter()
        .any(|piece| piece["hasVoice"] == true
            && piece["startSec"].as_f64().unwrap_or_default() < duration));
    eprintln!(
        "Local Whisper MP4: {result}, {stats}. WAV take: {} s",
        raw["durationSec"]
    );
    Ok(())
}

#[test]
fn missing_internal_holds_move_to_the_current_profile_before_edit_or_export() -> Result<()> {
    use openscreen_core::narration_clips::{duplicate_clip, insert_hold};
    let Some(exe) = test_ffmpeg()? else {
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
            "testsrc2=size=320x240:rate=25:duration=4",
            "-c:v",
            "mpeg4",
        ],
        &screen,
    )?;
    let mut doc = f.doc()?;
    let id = doc.timeline.clips[0].id.clone();
    let hold = insert_hold(&mut doc, &id, 1.4, 0.8)?;
    let duplicate = duplicate_clip(&mut doc, &hold)?;
    let asset_id = doc
        .timeline
        .clips
        .iter()
        .find(|c| c.id == hold)
        .unwrap()
        .asset_id
        .clone();
    let media = doc.assets.iter_mut().find(|a| a.id == asset_id).unwrap();
    let name = Path::new(&media.original_path)
        .file_name()
        .unwrap()
        .to_owned();
    let previous = f.root.join("retired-profile").join("narration-holds");
    let missing = previous.join(&name);
    media.original_path = missing.to_string_lossy().into();
    let current = f.config.join("narration-holds").join(&name);
    let doc = f.store.save_project(doc)?;
    let project = f.store.file_for("p");
    let saved = fs::read(&project)?;
    let view = f.call("getNarration", json!({}))?;
    let end = view["pieces"]
        .as_array()
        .and_then(|pieces| pieces.last())
        .and_then(|p| p["endSec"].as_f64())
        .context("last timestamp")?;
    ensure!((end - 5.6).abs() < 0.001, "{view}");
    assert!(!current.exists() && !previous.exists());
    assert_eq!(saved, fs::read(&project)?);
    #[cfg(feature = "compositor-bridge")]
    {
        let out = f.root.join("portable.mp4");
        let result = f.call(
            "exportVideo",
            json!({"outputPath":out,"width":320,"height":240,"fps":25}),
        )?;
        assert_eq!(result["frames"], 140);
        check_screen_content(&exe, &out, 140, 0)?;
        assert!(current.is_file());
        assert!(!previous.exists());
        assert_eq!(saved, fs::read(&project)?);
        fs::remove_file(&current)?;
    }
    f.checkpoint()?;
    f.edit(json!({"op":"duplicate","clipId":duplicate}))?;
    assert!(current.is_file() && !previous.exists());
    let saved: AxcutDocument = serde_json::from_slice(&fs::read(&project)?)?;
    assert_eq!(saved.assets.iter().filter(|a| a.id == asset_id).count(), 1);
    let restored = saved.assets.iter().find(|a| a.id == asset_id).unwrap();
    assert_eq!(Path::new(&restored.original_path), current);
    assert_eq!(
        saved
            .timeline
            .clips
            .iter()
            .filter(|c| c.asset_id == asset_id)
            .count(),
        3
    );
    let recovered = fs::read(&current)?;
    let mut invalid = doc.clone();
    for target in [
        f.root.join("other").join(&name),
        previous.join("freeze_abc.mp4"),
        previous.join("..").join("narration-holds").join(&name),
    ] {
        invalid
            .assets
            .iter_mut()
            .find(|a| a.id == asset_id)
            .unwrap()
            .original_path = target.to_string_lossy().into();
        f.store.save_project(invalid.clone())?;
        let original = fs::read(&project)?;
        let err = f.call_as(
            true,
            "editNarration",
            json!({"edit":{"op":"duplicate","clipId":hold}}),
            true,
        )?;
        ensure!(
            err.to_string().contains("invalid narration output"),
            "{err}"
        );
        assert_eq!(fs::read(&project)?, original);
        assert!(!target.exists() && !previous.exists());
        assert_eq!(fs::read(&current)?, recovered);
    }
    // Explicitly linked or bundled footage must survive even if it lives
    // under the name of a retired profile.
    fs::create_dir_all(&previous)?;
    fs::copy(&current, &missing)?;
    let mut linked = doc;
    openscreen_app::media_probe::prepare_document(&mut linked);
    assert_eq!(
        Path::new(
            &linked
                .assets
                .iter()
                .find(|a| a.id == asset_id)
                .unwrap()
                .original_path
        ),
        missing
    );
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn linked_hold_cache_cannot_redirect_a_new_render_to_another_directory() -> Result<()> {
    let f = Fixture::new()?;
    fs::write(f.root.join("screen.mp4"), b"no decoder should be reached")?;
    let foreign = f.root.join("foreign");
    fs::create_dir(&foreign)?;
    let cache = f.config.join("narration-holds");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&foreign, &cache)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // An NTFS junction is available without enabling Developer Mode.
        // A packaged test may run with a PATH limited to the application's DLLs.
        let powershell = PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot")?)
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        let result = Command::new(powershell)
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg("New-Item -ItemType Junction -Path $env:QA_HOLD_CACHE -Target $env:QA_HOLD_TARGET -ErrorAction Stop | Out-Null")
            .env("QA_HOLD_CACHE", &cache)
            .env("QA_HOLD_TARGET", &foreign)
            .output()?;
        ensure!(
            result.status.success(),
            "cannot create junction: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let metadata = fs::symlink_metadata(&cache).context("read junction metadata")?;
        assert_ne!(metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT, 0);
    }
    // Never resolve the cache through its junction. Windows can forbid
    // traversing an untrusted mount before the server sees our RPC.
    let target = fs::read_link(&cache).context("read test link target without following it")?;
    #[cfg(windows)]
    let target = {
        let path = target.to_string_lossy();
        PathBuf::from(path.strip_prefix(r"\\?\").unwrap_or(&path))
    };
    // A Windows runner can give TEMP as RUNNER~1 while the junction stores
    // the long name. Resolve the two real folders, never the junction.
    assert_eq!(target.canonicalize()?, foreign.canonicalize()?);
    f.checkpoint()?;
    let err = f.call_as(
        true,
        "editNarration",
        json!({"edit":{"op":"write","mode":"insert","target":{"start":0,"end":0},"text":"hello"}}),
        true,
    )?;
    ensure!(
        err.to_string()
            .contains("invalid narration cache directory"),
        "{err}"
    );
    assert!(foreign.read_dir()?.next().is_none());
    assert_eq!(f.doc()?.timeline.clips.len(), 1);
    #[cfg(windows)]
    fs::remove_dir(&cache)?;
    Ok(())
}

#[test]
fn explicit_avatar_reference_is_ephemeral_and_bound_to_sample_content() -> Result<()> {
    let Some(exe) = test_ffmpeg()? else {
        return Ok(());
    };
    let f = Fixture::new()?;
    f.checkpoint()?;
    let screen = f.root.join("screen.mp4");
    let microphone = f.root.join("recorded.wav");
    let video = f.root.join("private-presenter.mp4");
    let sample = f.root.join("private-sample.wav");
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
        &screen,
    )?;
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:size=320x240:rate=25:duration=4",
            "-c:v",
            "mpeg4",
        ],
        &video,
    )?;
    // A one-byte MP4 free box lets us change content without affecting
    // duration, decodability, filename, file size or modification time.
    fs::OpenOptions::new()
        .append(true)
        .open(&video)?
        .write_all(b"\0\0\0\x09free\0")?;
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=900:sample_rate=48000:duration=4",
            "-c:a",
            "pcm_s16le",
        ],
        &microphone,
    )?;
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=2",
            "-c:a",
            "pcm_s16le",
        ],
        &sample,
    )?;
    // The global profile intentionally lacks a webcam. The request must not
    // make another project's camera ready or overwrite this user's settings.
    let profile = avatar_store::AvatarProfile {
        style_prompt: "global profile".into(),
        ..Default::default()
    };
    avatar_store::save_avatar_profile(&f.config, &profile)?;
    let global_path = avatar_store::avatar_profile_path(&f.config);
    let global = fs::read(&global_path)?;
    let take=f.edit(json!({"op":"take","atSec":0.0,"durationSec":4.0,"mode":"overtype","voicePath":microphone,"text":"Welcome"}))?;
    let word = &take["pieces"][0];
    f.edit(json!({"op":"setMedia","target":{"start":word["start"],"end":word["end"]},"voice":false,"camera":true}))?;
    assert_eq!(f.call("reviewNarration", json!({}))?["ready"], false);
    let reference =
        json!({"videoSamplePath":video,"voiceSamplePath":sample,"voiceTranscript":"Example"});
    let args = json!({"avatarReference":reference});
    assert_eq!(
        f.call_as(false, "reviewNarration", args.clone(), true)?["error"],
        "consent_required"
    );
    for invalid in [
        json!({"videoSamplePath":"relative.mp4"}),
        json!({"videoSamplePath":video,"openStudio":true}),
        json!({"videoSamplePath":video,"voiceSamplePath":screen}),
        json!({"videoSamplePath":video,"voiceTranscript":"no WAV"}),
    ] {
        f.call_as(
            true,
            "reviewNarration",
            json!({"avatarReference":invalid}),
            true,
        )?;
    }
    let view = f.call("reviewNarration", args.clone())?;
    assert_eq!(view["avatarReference"]["videoUsed"], true, "{view}");
    assert_eq!(view["avatarReference"]["voiceSampleUsed"], false);
    assert_eq!(view["voiceRequests"], 0);
    assert_eq!(view["cameraRequests"], 1);
    assert!(!view.to_string().contains("private-"));
    f.call_as(true, "generateNarration", args.clone(), true)?;
    f.call_as(
        true,
        "generateNarration",
        json!({"avatarReference":reference,"reviewId":view["reviewId"]}),
        true,
    )?;
    let before = f.doc()?;
    assert!(before
        .assets
        .iter()
        .all(|asset| asset.camera_track.is_none()));
    let settings = settings_store::load_persisted_settings(&f.config);
    let plan = narration_media::plan_with_reference(
        &before,
        &f.config,
        settings.tts_audio_config,
        &serde_json::from_value(reference.clone())?,
    )?;
    assert_eq!(view["reviewId"], plan.review_id());
    assert_eq!(plan.cameras[0].reference, video);
    assert_eq!(plan.cameras[0].frames[0].parts[0].sound.path, microphone);
    fs::create_dir_all(&plan.dir)?;
    ffmpeg(
        &exe,
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:rate=25:size=320x240:duration=4",
            "-c:v",
            "mpeg4",
        ],
        &plan.cameras[0].frames[0].file,
    )?;
    let free = f.call("reviewNarration", args.clone())?;
    assert_eq!(free["ready"], true, "{free}");
    assert_eq!(free["paid"], false);
    assert_eq!(f.call("reviewNarration", json!({}))?["ready"], false);
    let approved = json!({"avatarReference":reference,"reviewId":free["reviewId"]});
    for path in [&sample, &video] {
        let stamp = path.metadata()?.modified()?;
        let original = fs::read(path)?;
        let mut changed = original.clone();
        *changed.last_mut().unwrap() ^= 1;
        let replace = |bytes: &[u8]| -> Result<()> {
            fs::write(path, bytes)?;
            fs::OpenOptions::new()
                .write(true)
                .open(path)?
                .set_modified(stamp)?;
            Ok(())
        };
        replace(&changed)?;
        let err = f.call_as(true, "generateNarration", approved.clone(), true)?;
        ensure!(err.to_string().contains("changed"), "{err}");
        replace(&original)?;
        assert_eq!(before, f.doc()?);
    }
    let generated = f.call("generateNarration", approved)?;
    assert_eq!(generated["cameraClips"], 1);
    assert_eq!(generated["voicePassages"], 0);
    let view = f.call("getNarration", json!({}))?;
    assert_eq!(view["pieces"][0]["hasCamera"], true);
    assert_eq!(view["pieces"][0]["hasVoice"], true);
    assert_eq!(view["pieces"][0]["generatedVoice"], false);
    let marker = &view["cameraPassages"][0];
    let restored=f.edit(json!({"op":"restore","clipId":marker["clipId"],"sourceSec":marker["sourceSec"],"layer":"camera"}))?;
    assert_eq!(restored["pieces"][0]["hasCamera"], false);
    assert_eq!(restored["pieces"][0]["hasVoice"], true);
    // A cloning-capable model with automatic speaker selection must plan
    // against the supplied WAV rather than borrowing a global speaker.
    let mut config = settings_store::load_persisted_settings(&f.config);
    config.tts_audio_config.fal_voice_model = "minimax-2.8-hd".into();
    config.tts_audio_config.tts_voice = settings_store::AUTO_CLONE_VOICE_ID.into();
    settings_store::save_persisted_settings(&f.config, &config)?;
    f.edit(json!({"op":"setMedia","target":{"start":word["start"],"end":word["end"]},"voice":true,"camera":false}))?;
    let cloning = f.call("reviewNarration", args.clone())?;
    assert_eq!(
        cloning["avatarReference"]["voiceSampleUsed"], true,
        "{cloning}"
    );
    assert_eq!(cloning["cloneRequired"], true);
    let voice = narration_media::plan_with_reference(
        &f.doc()?,
        &f.config,
        config.tts_audio_config,
        &serde_json::from_value(reference.clone())?,
    )?;
    assert_eq!(voice.speaker.sample.as_ref(), Some(&sample));
    assert_eq!(voice.speaker.sample_text, "Example");
    assert_eq!(voice.review_id(), cloning["reviewId"]);
    // Seed a synthetic cache hit. The actual provider is never contacted.
    fs::copy(&microphone, &voice.voices[0].raw)?;
    let free = f.call("reviewNarration", args)?;
    assert_eq!(free["paid"], false);
    let result = f.call(
        "generateNarration",
        json!({"avatarReference":reference,"reviewId":free["reviewId"]}),
    )?;
    assert_eq!(result["voicePassages"], 1);
    assert_eq!(result["cameraClips"], 0);
    let saved = f.doc()?;
    assert!(saved
        .legacy_editor
        .as_ref()
        .and_then(|v| v.get("narrationSpeaker"))
        .is_none());
    assert!(!serde_json::to_string(&f.doc()?)?.contains("private-"));
    assert_eq!(fs::read(global_path)?, global);
    assert_eq!(avatar_store::avatar_dir(&f.config).read_dir()?.count(), 1);
    Ok(())
}

#[test]
fn tr3_07_final_hold_has_the_last_real_picture_on_variable_rate_footage() -> Result<()> {
    let Some(exe) = test_ffmpeg()? else {
        return Ok(());
    };
    let f = Fixture::new()?;
    let screen = f.root.join("screen.mp4");
    // All but the last frame are red. The longer audio stream means a
    // duration-minus-one-frame seek lands well beyond the video track.
    ffmpeg(&exe,&["-f","lavfi","-i","color=c=red:size=320x240:rate=30:duration=2",
        "-f","lavfi","-i","sine=frequency=600:duration=3.35",
        "-vf","drawbox=x=0:y=0:w=320:h=240:c=lime:t=fill:enable='eq(n,59)',select='eq(n,59)+not(mod(n,3))'",
        "-fps_mode","vfr","-c:v","mpeg4","-c:a","aac"],&screen)?;
    let mut doc = f.doc()?;
    doc.assets[0].duration_sec = Some(3.35);
    doc.assets[0].video.as_mut().unwrap().fps = 0.;
    let main = &mut doc.timeline.clips[0];
    main.timeline_end_sec = 3.35;
    main.source_end_sec = Some(3.35);
    f.store.save_project(doc)?;
    f.checkpoint()?;
    let sheet = f.call("getNarration", json!({}))?;
    let end = sheet["text"]
        .as_str()
        .context("project transcript")?
        .chars()
        .count();
    f.edit(json!({"op":"write","mode":"insert","text":"Fin","target":{"start":end,"end":end}}))?;
    let saved = f.doc()?;
    let last = saved.timeline.clips.last().context("inserted clip")?;
    let meta = last.inserted_speech.as_ref().context("hold metadata")?;
    ensure!((meta.split_source_sec - 3.35).abs() < 0.001, "{meta:?}");
    let file = Path::new(
        &saved
            .assets
            .iter()
            .find(|a| a.id == last.asset_id)
            .context("hold asset")?
            .original_path,
    );
    let decode = |path: &Path, reference: bool| -> Result<Vec<u8>> {
        let mut command = Command::new(&exe);
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if reference {
            command.args(["-sseof", "-0.25"]);
        }
        command.arg("-i").arg(path).args(["-map", "0:v:0", "-an"]);
        if reference {
            command.args(["-vf", "reverse,scale=32:24", "-frames:v", "1"]);
        } else {
            command.args(["-vf", "scale=32:24"]);
        }
        let result = command
            .args(["-pix_fmt", "rgb24", "-f", "rawvideo", "pipe:1"])
            .output()?;
        ensure!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        Ok(result.stdout)
    };
    const FRAME: usize = 32 * 24 * 3;
    let data = decode(file, false)?;
    assert_eq!(data.len(), FRAME * 12);
    for rgb in data.as_chunks::<3>().0 {
        ensure!(
            rgb[1] > 180 && rgb[0] < 60 && rgb[2] < 60,
            "Expected the final green frame, got {rgb:?}"
        );
    }
    // Optional real 2.5.0 VM regression. Read a copy, relink the recording
    // beside it, and keep both the original project and its footage untouched.
    let Some(dir) = std::env::var_os("OPENSCREEN_MCP_TR3_07") else {
        return Ok(());
    };
    let d = Fixture::new()?;
    let dir = PathBuf::from(dir);
    let path = dir.join("StableCopy.openscreen");
    let original = fs::read(&path)?;
    let mut vm: AxcutDocument = serde_json::from_slice(&original)?;
    vm.project.id = "p".into();
    let recording = dir.join("recording-1797553430408.mp4");
    vm.assets[0].original_path = recording.to_string_lossy().into();
    let end = vm.timeline.clips.last().context("VM final hold")?;
    assert_eq!(end.inserted_speech.as_ref().unwrap().text, "Fin");
    let last_id = end.id.clone();
    d.store.save_project(vm)?;
    d.checkpoint()?;
    #[cfg(feature = "compositor-bridge")]
    {
        let output = d.root.join("vm-export.mp4");
        let report = d.call(
            "exportVideo",
            json!({"outputPath":output,"width":640,"height":480,"fps":30}),
        )?;
        let duration = report["durationSec"].as_f64().context("duration")?;
        ensure!((duration - 7.29).abs() < 0.05, "{report}");
        let rendered = decode(&output, false)?;
        ensure!(rendered.len() >= FRAME * 218, "Incomplete VM export");
        eprintln!(
            "VM export: {} frames, {duration:.3} seconds",
            report["frames"]
        );
    }
    d.edit(json!({"op":"duplicate","clipId":last_id}))?;
    let saved = d.doc()?;
    let asset = &saved
        .timeline
        .clips
        .iter()
        .find(|c| c.id == last_id)
        .unwrap()
        .asset_id;
    let frozen = Path::new(
        &saved
            .assets
            .iter()
            .find(|a| a.id == *asset)
            .unwrap()
            .original_path,
    );
    let real = decode(frozen, false)?;
    let expected = decode(&recording, true)?;
    assert_eq!(expected.len(), FRAME);
    assert_eq!(real.len(), FRAME * 12);
    let max_error = real
        .as_chunks::<FRAME>()
        .0
        .iter()
        .map(|frame| {
            frame
                .iter()
                .zip(&expected)
                .map(|(a, b)| a.abs_diff(*b) as usize)
                .sum::<usize>()
        })
        .max()
        .unwrap() as f64
        / FRAME as f64;
    ensure!(
        max_error < 8.,
        "VM freeze differs from the last source frame by {max_error:.2} / 255"
    );
    assert_eq!(fs::read(path)?, original);
    eprintln!("TR3-07 real VM hold: 12 frames, maximum mean pixel error {max_error:.3} / 255");
    Ok(())
}

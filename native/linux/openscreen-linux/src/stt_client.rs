//! Real Whisper STT client wiring `openscreen_core::stt::TcpWhisperTransport`,
//! Silero VAD filtering (`filter_segments_by_vad`), and word boundary anchoring
//! (`anchor_words_on_speech`) into `AxcutTranscript`.

use std::path::{Path, PathBuf};

use anyhow::Result;
use openscreen_core::document::{
    AxcutTranscript, AxcutTranscriptSegment, AxcutWord, TranscriptSegmentKind, WordSource,
};
use openscreen_core::stt::{
    anchor_words_on_speech, filter_segments_by_vad, normalize_whisper_inference, SttBackend,
    SttPhraseSegment, SttTiming, SttTransport, SttVadSegment, SttWordSegment, TcpWhisperTransport,
};

pub const DEFAULT_WHISPER_PORT: u16 = 48_111;

pub fn default_whisper_transport() -> TcpWhisperTransport {
    let port = std::env::var("OPENSCREEN_WHISPER_PORT")
        .ok()
        .and_then(|v| v.parse::<u16>().ok())
        .unwrap_or(DEFAULT_WHISPER_PORT);
    TcpWhisperTransport::new("127.0.0.1", port)
}

/// Call `whisper-stt-server` (`TcpWhisperTransport` or any `SttTransport`), apply VAD filtering
/// and word boundary anchoring, and produce an `AxcutTranscript`.
pub fn transcribe_wav_to_axcut(
    transport: &dyn SttTransport,
    asset_id: &str,
    wav_bytes: &[u8],
    wav_filename: &str,
    language: Option<&str>,
    glossary_prompt: Option<&str>,
    duration_sec: Option<f64>,
) -> Result<AxcutTranscript> {
    let raw = transport.infer(wav_bytes, wav_filename, language, glossary_prompt)?;
    let resp = normalize_whisper_inference(
        PathBuf::from(wav_filename),
        SttBackend::WhispercppCpu,
        raw,
        None,
        duration_sec,
        SttTiming::default(),
    );

    let mut segments = Vec::with_capacity(resp.segments.len());
    let mut words = Vec::new();

    for seg in resp.segments {
        let word_ids: Vec<String> = seg.words.iter().map(|w| w.id.clone()).collect();
        for w in seg.words {
            words.push(AxcutWord {
                fragment_of: None,
                id: w.id,
                segment_id: seg.id.clone(),
                start_sec: w.start_sec,
                end_sec: w.end_sec,
                text: w.text,
                original_text: None,
                source: Some(WordSource::Asr),
                camera_requested: None,
                keep_voice: false,
            });
        }
        segments.push(AxcutTranscriptSegment {
            id: seg.id,
            kind: TranscriptSegmentKind::Speech,
            start_sec: seg.start_sec,
            end_sec: seg.end_sec,
            text: seg.text,
            word_ids,
        });
    }

    Ok(AxcutTranscript {
        asset_id: asset_id.to_string(),
        language: resp
            .detected_language
            .unwrap_or_else(|| language.unwrap_or("en").to_string()),
        source_dsl_path: None,
        source_json_path: None,
        segments,
        words,
    })
}

/// Re-align `AxcutWord` tokens against Silero VAD speech windows using `anchor_words_on_speech`
/// and `filter_segments_by_vad`.
pub fn realign_transcript_with_vad(
    transcript: &mut AxcutTranscript,
    vad_segments: &[SttVadSegment],
) {
    let stt_words: Vec<SttWordSegment> = transcript
        .words
        .iter()
        .map(|w| SttWordSegment {
            id: w.id.clone(),
            text: w.text.clone(),
            start_sec: w.start_sec,
            end_sec: w.end_sec,
            confidence: None,
        })
        .collect();
    let anchored = anchor_words_on_speech(stt_words, vad_segments);

    let phrase = vec![SttPhraseSegment {
        id: "seg_1".to_string(),
        start_sec: anchored.first().map(|w| w.start_sec).unwrap_or(0.0),
        end_sec: anchored.last().map(|w| w.end_sec).unwrap_or(0.0),
        text: anchored
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" "),
        words: anchored.clone(),
        confidence: None,
    }];
    let filtered = filter_segments_by_vad(&phrase, vad_segments, 0.15);
    let kept_ids: std::collections::HashSet<&str> = filtered
        .iter()
        .flat_map(|s| s.words.iter().map(|w| w.id.as_str()))
        .collect();

    transcript
        .words
        .retain(|w| kept_ids.contains(w.id.as_str()));
    for w in &mut transcript.words {
        if let Some(updated) = anchored.iter().find(|a| a.id == w.id) {
            w.start_sec = updated.start_sec;
            w.end_sec = updated.end_sec;
        }
    }
}

/// Returns `true` when starting local Whisper transcription would have to download the
/// canonical ~266 MB Whisper Small + Silero VAD models because no compatible local model
/// is currently installed on disk (#1733).
pub fn needs_whisper_model_download(config_dir: &Path, configured_model: Option<&str>) -> bool {
    let model = configured_model.map(str::trim).filter(|m| !m.is_empty());
    openscreen_app::local_stt::discover_local_whisper_model(config_dir, model).is_none()
}

/// User response to the opt-in Whisper/VAD (~266 MB) download confirmation dialog (#1733).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhisperDownloadChoice {
    Download,
    NotNow,
    DisableAuto,
}

impl WhisperDownloadChoice {
    pub fn from_response(id: &str) -> Self {
        match id {
            "download" => Self::Download,
            "disable" => Self::DisableAuto,
            _ => Self::NotNow,
        }
    }
}

/// Action returned by [`WhisperDownloadConsent::evaluate_auto_transcribe`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AutoTranscribeGate {
    /// Model is already installed (or download was approved) — start transcription immediately.
    RunNow,
    /// Model is missing and no prompt is open yet — show the opt-in confirmation dialog.
    PromptUser,
    /// Prompt is already open (asset queued) or user declined this session — do not download.
    Skip,
}

/// Coordinates opt-in consent before automatic transcription downloads ~266 MB of
/// Whisper/VAD models (#1733), avoiding duplicate prompts when multiple assets arrive.
#[derive(Debug, Default)]
pub struct WhisperDownloadConsent {
    prompt_open: bool,
    approved: bool,
    declined_this_session: bool,
    pending_asset_ids: Vec<String>,
}

impl WhisperDownloadConsent {
    pub fn evaluate_auto_transcribe(
        &mut self,
        asset_id: &str,
        model_missing: bool,
    ) -> AutoTranscribeGate {
        if !model_missing || self.approved {
            return AutoTranscribeGate::RunNow;
        }
        if self.declined_this_session {
            return AutoTranscribeGate::Skip;
        }
        if !self.pending_asset_ids.iter().any(|id| id == asset_id) {
            self.pending_asset_ids.push(asset_id.to_string());
        }
        if self.prompt_open {
            AutoTranscribeGate::Skip
        } else {
            self.prompt_open = true;
            AutoTranscribeGate::PromptUser
        }
    }

    pub fn resolve_choice(&mut self, choice: WhisperDownloadChoice) -> Vec<String> {
        self.prompt_open = false;
        match choice {
            WhisperDownloadChoice::Download => {
                self.approved = true;
                self.declined_this_session = false;
                std::mem::take(&mut self.pending_asset_ids)
            }
            WhisperDownloadChoice::NotNow | WhisperDownloadChoice::DisableAuto => {
                self.declined_this_session = true;
                self.pending_asset_ids.clear();
                Vec::new()
            }
        }
    }

    pub fn is_approved(&self) -> bool {
        self.approved
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    #[test]
    fn tcp_whisper_transport_transcribes_and_snaps_vad_to_axcut_transcript() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut content_length = 0usize;
            loop {
                let mut line = String::new();
                let n = reader.read_line(&mut line).unwrap();
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
            }
            let mut body = vec![0u8; content_length];
            reader.read_exact(&mut body).unwrap();

            let payload = r#"{
                "text": "Hello Linux",
                "language": "en",
                "vad_segments": [{"startSec": 1.0, "endSec": 2.4}],
                "segments": [{
                    "id": 0,
                    "start": 0.4,
                    "end": 2.9,
                    "text": "Hello Linux",
                    "words": [
                        {"word": "Hello", "start": 0.4, "end": 1.4, "probability": 0.94},
                        {"word": "Linux", "start": 1.4, "end": 2.9, "probability": 0.92}
                    ]
                }]
            }"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                payload.len(),
                payload
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });

        let client = TcpWhisperTransport::new("127.0.0.1", port);
        let mut tr = transcribe_wav_to_axcut(
            &client,
            "a1",
            b"RIFFdemo",
            "audio.wav",
            Some("en"),
            Some("OpenScreen"),
            Some(5.0),
        )
        .unwrap();
        assert_eq!(tr.asset_id, "a1");
        assert_eq!(tr.words.len(), 2);
        assert!((tr.words[0].start_sec - 1.0).abs() < 1e-6);

        realign_transcript_with_vad(
            &mut tr,
            &[SttVadSegment {
                start_sec: 1.0,
                end_sec: 2.0,
            }],
        );
        assert_eq!(tr.words.len(), 2);
        server.join().unwrap();
    }

    #[test]
    fn whisper_download_consent_blocks_silent_download_and_coalesces_assets() {
        let mut consent = WhisperDownloadConsent::default();

        // When model is already present, transcription proceeds immediately without prompting.
        assert_eq!(
            consent.evaluate_auto_transcribe("a0", false),
            AutoTranscribeGate::RunNow
        );

        // Missing model triggers a single prompt and queues additional assets without stacking.
        assert_eq!(
            consent.evaluate_auto_transcribe("a1", true),
            AutoTranscribeGate::PromptUser
        );
        assert_eq!(
            consent.evaluate_auto_transcribe("a2", true),
            AutoTranscribeGate::Skip
        );
        assert_eq!(
            consent.evaluate_auto_transcribe("a1", true),
            AutoTranscribeGate::Skip
        );

        // Declining cancels queued assets and suppresses further auto-prompts in this session.
        assert!(consent.resolve_choice(WhisperDownloadChoice::NotNow).is_empty());
        assert!(!consent.is_approved());
        assert_eq!(
            consent.evaluate_auto_transcribe("a3", true),
            AutoTranscribeGate::Skip
        );

        // Approving drains all queued assets once and marks the session approved.
        let mut approved = WhisperDownloadConsent::default();
        assert_eq!(
            approved.evaluate_auto_transcribe("b1", true),
            AutoTranscribeGate::PromptUser
        );
        assert_eq!(
            approved.evaluate_auto_transcribe("b2", true),
            AutoTranscribeGate::Skip
        );
        assert_eq!(
            approved.resolve_choice(WhisperDownloadChoice::Download),
            vec!["b1".to_string(), "b2".to_string()]
        );
        assert!(approved.is_approved());
        assert_eq!(
            approved.evaluate_auto_transcribe("b3", true),
            AutoTranscribeGate::RunNow
        );

        assert_eq!(
            WhisperDownloadChoice::from_response("download"),
            WhisperDownloadChoice::Download
        );
        assert_eq!(
            WhisperDownloadChoice::from_response("disable"),
            WhisperDownloadChoice::DisableAuto
        );
        assert_eq!(
            WhisperDownloadChoice::from_response("cancel"),
            WhisperDownloadChoice::NotNow
        );
    }

    #[test]
    fn needs_whisper_model_download_detects_installed_dtw_safe_model() {
        let dir = std::env::temp_dir().join(format!(
            "os_stt_optin_{}",
            openscreen_core::store::next_unique_id("m")
        ));
        let model_dir = dir.join("stt-models").join("whisper-ggml");
        std::fs::create_dir_all(&model_dir).unwrap();
        let model_file = model_dir.join("ggml-small-q8_0.bin");
        std::fs::write(&model_file, b"stub").unwrap();
        assert!(!needs_whisper_model_download(&dir, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

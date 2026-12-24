//! Native Speech-to-Text (STT) catalog, SHA-256 verification, Silero VAD filtering,
//! word boundary snapping, and `whisper-stt-server` HTTP client contract.
//!
//! Mirrors `electron/stt/modelManager.ts`, `electron/stt/snapWordBoundaries.ts`,
//! `electron/stt/transcriptionContract.ts`, and `electron/stt/whisperServer.ts`.

use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::document::{AxcutDocument, AxcutTranscript, AxcutWord, WordSource};

pub const MIN_WORD_SEC: f64 = 0.02;
pub const MAX_ANCHOR_SEC: f64 = 1.0;
pub const TAIL_SEC: f64 = 0.1;
pub const STT_MEDIA_UNREADABLE: &str = "stt:media-unreadable";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SttModelSpec {
    pub id: &'static str,
    pub cache_dir: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    pub expected_sha256: &'static str,
    pub approximate_bytes: u64,
}

pub const WHISPER_MODEL: SttModelSpec = SttModelSpec {
    id: "whisper-small-q8_0",
    cache_dir: "whisper-ggml",
    file: "ggml-small-q8_0.bin",
    url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q8_0.bin",
    expected_sha256: "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f",
    approximate_bytes: 264_000_000,
};

pub const SILERO_VAD_MODEL: SttModelSpec = SttModelSpec {
    id: "silero-vad-v6.2.0",
    cache_dir: "whisper-ggml",
    file: "ggml-silero-v6.2.0.bin",
    url: "https://huggingface.co/ggml-org/whisper-vad/resolve/9ffd54a1e1ee413ddf265af9913beaf518d1639b/ggml-silero-v6.2.0.bin",
    expected_sha256: "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
    approximate_bytes: 885_098,
};

pub const CTC_ALIGNER_EN: SttModelSpec = SttModelSpec {
    id: "ctc-aligner-en",
    cache_dir: "ctc-aligner",
    file: "w2v-en-base-q8_0.gguf",
    url: "https://github.com/getopenscreen/openscreen/releases/download/v0.0.0-ctc-aligners-1/w2v-en-base-q8_0.gguf",
    expected_sha256: "b7f21a97208f368d3505bd9a7bc9ff3795b1169d8e3b036028082eb25eb464ae",
    approximate_bytes: 109_040_064,
};

pub const CTC_ALIGNER_FR: SttModelSpec = SttModelSpec {
    id: "ctc-aligner-fr",
    cache_dir: "ctc-aligner",
    file: "w2v-fr-large-q8_0.gguf",
    url: "https://github.com/getopenscreen/openscreen/releases/download/v0.0.0-ctc-aligners-1/w2v-fr-large-q8_0.gguf",
    expected_sha256: "e3c284da3e27564db07ac226bf6402a4d7856b806455b3e0f5283f29f9495f48",
    approximate_bytes: 348_037_120,
};

pub const STT_MODELS: &[SttModelSpec] = &[WHISPER_MODEL, SILERO_VAD_MODEL];
pub const CTC_ALIGNERS: &[SttModelSpec] = &[CTC_ALIGNER_EN, CTC_ALIGNER_FR];

/// Downloadable Whisper GGML model catalog entry shared across Windows, Linux, and macOS UIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperCatalogEntry {
    pub id: &'static str,
    pub display_name: &'static str,
    pub filename_prefix: &'static str,
    pub target_filename: &'static str,
    pub size_label: &'static str,
    pub shared_index: Option<usize>,
    pub download_url: &'static str,
    pub approximate_bytes: u64,
    /// Whether this model produces reliable DTW word timestamps in `whisper.cpp`.
    pub dtw_compatible: bool,
}

pub const WHISPER_DOWNLOAD_CATALOG: &[WhisperCatalogEntry] = &[
    WhisperCatalogEntry {
        id: "tiny",
        display_name: "Tiny",
        filename_prefix: "ggml-tiny",
        target_filename: "ggml-tiny.bin",
        size_label: "75 MB",
        shared_index: Some(0),
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-tiny.bin",
        approximate_bytes: 77_700_000,
        dtw_compatible: false,
    },
    WhisperCatalogEntry {
        id: "base",
        display_name: "Base",
        filename_prefix: "ggml-base",
        target_filename: "ggml-base.bin",
        size_label: "142 MB",
        shared_index: Some(1),
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
        approximate_bytes: 147_900_000,
        dtw_compatible: false,
    },
    WhisperCatalogEntry {
        id: "small",
        display_name: "Small",
        filename_prefix: "ggml-small",
        target_filename: WHISPER_MODEL.file,
        size_label: "264 MB",
        shared_index: Some(2),
        download_url: WHISPER_MODEL.url,
        approximate_bytes: WHISPER_MODEL.approximate_bytes,
        dtw_compatible: true,
    },
    WhisperCatalogEntry {
        id: "medium",
        display_name: "Medium",
        filename_prefix: "ggml-medium",
        target_filename: "ggml-medium.bin",
        size_label: "769 MB",
        shared_index: Some(3),
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-medium.bin",
        approximate_bytes: 769_000_000,
        dtw_compatible: false,
    },
    WhisperCatalogEntry {
        id: "large-v3-turbo",
        display_name: "Large v3 Turbo",
        filename_prefix: "ggml-large-v3-turbo",
        target_filename: "ggml-large-v3-turbo-q5_0.bin",
        size_label: "574 MB",
        shared_index: None,
        download_url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin",
        approximate_bytes: 574_000_000,
        dtw_compatible: false,
    },
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttModelPaths {
    pub whisper_path: PathBuf,
    pub vad_path: PathBuf,
}

/// Resolve local filesystem paths for the Whisper and Silero VAD models under `models_dir`.
pub fn resolve_model_paths(models_dir: &Path) -> SttModelPaths {
    SttModelPaths {
        whisper_path: models_dir
            .join(WHISPER_MODEL.cache_dir)
            .join(WHISPER_MODEL.file),
        vad_path: models_dir
            .join(SILERO_VAD_MODEL.cache_dir)
            .join(SILERO_VAD_MODEL.file),
    }
}

/// Resolve the CTC aligner path for an ISO 639-1 language code (`en`, `fr`, etc.).
pub fn resolve_aligner_path(models_dir: &Path, language: &str) -> Option<PathBuf> {
    let base = language.split(['-', '_']).next()?.to_ascii_lowercase();
    let spec = match base.as_str() {
        "en" => &CTC_ALIGNER_EN,
        "fr" => &CTC_ALIGNER_FR,
        _ => return None,
    };
    Some(models_dir.join(spec.cache_dir).join(spec.file))
}

/// Serialize the complete STT + CTC aligner model catalog as JSON (useful over C-ABI / CLI).
pub fn model_manifest_json() -> Result<String> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Manifest<'a> {
        models: &'a [SttModelSpec],
        ctc_aligners: &'a [SttModelSpec],
        whisper_catalog: &'a [WhisperCatalogEntry],
    }
    Ok(serde_json::to_string_pretty(&Manifest {
        models: STT_MODELS,
        ctc_aligners: CTC_ALIGNERS,
        whisper_catalog: WHISPER_DOWNLOAD_CATALOG,
    })?)
}

// ---------------------------------------------------------------------------
// Pure-Rust FIPS 180-4 SHA-256 (zero external crate dependencies)
// ---------------------------------------------------------------------------

const SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

struct Sha256 {
    state: [u32; 8],
    buffer: [u8; 64],
    buffer_len: usize,
    total_bits: u64,
}

impl Sha256 {
    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            buffer: [0u8; 64],
            buffer_len: 0,
            total_bits: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, w_slot) in w[..16].iter_mut().enumerate() {
            let o = i * 4;
            *w_slot = u32::from_be_bytes([block[o], block[o + 1], block[o + 2], block[o + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64) * 8);
        if self.buffer_len > 0 {
            let need = 64 - self.buffer_len;
            if data.len() < need {
                self.buffer[self.buffer_len..self.buffer_len + data.len()].copy_from_slice(data);
                self.buffer_len += data.len();
                return;
            }
            self.buffer[self.buffer_len..64].copy_from_slice(&data[..need]);
            let block = self.buffer;
            self.compress(&block);
            self.buffer_len = 0;
            data = &data[need..];
        }
        while data.len() >= 64 {
            let block: &[u8; 64] = data[..64].try_into().expect("slice is 64 bytes");
            self.compress(block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buffer[..data.len()].copy_from_slice(data);
            self.buffer_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 32] {
        self.buffer[self.buffer_len] = 0x80;
        self.buffer_len += 1;
        if self.buffer_len > 56 {
            self.buffer[self.buffer_len..64].fill(0);
            let block = self.buffer;
            self.compress(&block);
            self.buffer_len = 0;
        }
        self.buffer[self.buffer_len..56].fill(0);
        self.buffer[56..64].copy_from_slice(&self.total_bits.to_be_bytes());
        let block = self.buffer;
        self.compress(&block);

        let mut out = [0u8; 32];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

pub fn sha256_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = sha256_bytes(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn sha256_file_hex(path: &Path) -> Result<String> {
    let file =
        File::open(path).with_context(|| format!("failed to open {} for SHA-256", path.display()))?;
    let mut reader = BufReader::new(file);
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

pub fn verify_sha256_bytes(data: &[u8], expected_hex: &str) -> bool {
    sha256_hex(data).eq_ignore_ascii_case(expected_hex.trim())
}

pub fn verify_sha256_file(path: &Path, expected_hex: &str) -> Result<bool> {
    Ok(sha256_file_hex(path)?.eq_ignore_ascii_case(expected_hex.trim()))
}

// ---------------------------------------------------------------------------
// Transcription Contracts (`electron/stt/transcriptionContract.ts`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SttBackend {
    #[serde(rename = "whispercpp-metal")]
    WhispercppMetal,
    #[serde(rename = "whispercpp-vulkan")]
    WhispercppVulkan,
    #[serde(rename = "whispercpp-cuda")]
    WhispercppCuda,
    #[default]
    #[serde(rename = "whispercpp-cpu")]
    WhispercppCpu,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttWordSegment {
    pub id: String,
    pub text: String,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttPhraseSegment {
    pub id: String,
    pub start_sec: f64,
    pub end_sec: f64,
    pub text: String,
    #[serde(default)]
    pub words: Vec<SttWordSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttVadSegment {
    #[serde(alias = "start")]
    pub start_sec: f64,
    #[serde(alias = "end")]
    pub end_sec: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttTiming {
    pub total_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ffmpeg_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inference_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vad_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub align_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttTranscribeRequest {
    pub media_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SttTranscribeResponse {
    pub asset_path: PathBuf,
    pub backend: SttBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detected_language: Option<String>,
    pub segments: Vec<SttPhraseSegment>,
    #[serde(default)]
    pub vad_segments: Vec<SttVadSegment>,
    pub timing: SttTiming,
}

// ---------------------------------------------------------------------------
// Silero VAD filtering & word boundary snapping (`snapWordBoundaries.ts`)
// ---------------------------------------------------------------------------

/// Keep only words whose intervals intersect at least one Silero VAD speech window
/// (with optional symmetric tolerance `pad_sec`).
pub fn filter_words_by_vad(
    words: &[SttWordSegment],
    vad_segments: &[SttVadSegment],
    pad_sec: f64,
) -> Vec<SttWordSegment> {
    if vad_segments.is_empty() {
        return words.to_vec();
    }
    let pad = pad_sec.max(0.0);
    words
        .iter()
        .filter(|w| {
            vad_segments
                .iter()
                .any(|v| w.end_sec >= v.start_sec - pad && w.start_sec <= v.end_sec + pad)
        })
        .cloned()
        .collect()
}

/// Filter phrase segments against Silero VAD windows and drop phrases left with no words.
pub fn filter_segments_by_vad(
    segments: &[SttPhraseSegment],
    vad_segments: &[SttVadSegment],
    pad_sec: f64,
) -> Vec<SttPhraseSegment> {
    if vad_segments.is_empty() {
        return segments.to_vec();
    }
    let pad = pad_sec.max(0.0);
    segments
        .iter()
        .filter_map(|seg| {
            let kept_words = filter_words_by_vad(&seg.words, vad_segments, pad);
            let seg_overlaps = vad_segments
                .iter()
                .any(|v| seg.end_sec >= v.start_sec - pad && seg.start_sec <= v.end_sec + pad);
            if !seg_overlaps || (!seg.words.is_empty() && kept_words.is_empty()) {
                return None;
            }
            let text = if kept_words.is_empty() {
                seg.text.clone()
            } else {
                kept_words
                    .iter()
                    .map(|w| w.text.trim())
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            let start_sec = kept_words
                .first()
                .map(|w| w.start_sec)
                .unwrap_or(seg.start_sec);
            let end_sec = kept_words.last().map(|w| w.end_sec).unwrap_or(seg.end_sec);
            Some(SttPhraseSegment {
                id: seg.id.clone(),
                start_sec,
                end_sec,
                text,
                words: kept_words,
                confidence: seg.confidence,
            })
        })
        .collect()
}

/// Clamp and monotonic-repair word timestamps (`ownWords` from `snapWordBoundaries.ts`).
/// Guarantees each word sits within `[0, duration_sec]` (if known), preserves non-overlapping
/// monotonicity, and enforces at least [`MIN_WORD_SEC`] duration when space permits.
pub fn own_words(mut words: Vec<SttWordSegment>, duration_sec: Option<f64>) -> Vec<SttWordSegment> {
    if words.is_empty() {
        return words;
    }
    words.sort_by(|a, b| {
        a.start_sec
            .partial_cmp(&b.start_sec)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let max_end = duration_sec.filter(|d| d.is_finite() && *d > 0.0);
    let mut prev_end = 0.0_f64;

    for w in &mut words {
        let mut start = if w.start_sec.is_finite() {
            w.start_sec.max(0.0)
        } else {
            prev_end
        };
        if start < prev_end {
            start = prev_end;
        }
        let mut end = if w.end_sec.is_finite() {
            w.end_sec
        } else {
            start + MIN_WORD_SEC
        };
        if end < start + MIN_WORD_SEC {
            end = start + MIN_WORD_SEC;
        }
        if let Some(limit) = max_end {
            if start > limit {
                start = (limit - MIN_WORD_SEC).max(prev_end).min(limit);
            }
            if end > limit {
                end = limit.max(start);
            }
        }
        w.start_sec = round_ms(start);
        w.end_sec = round_ms(end);
        prev_end = w.end_sec;
    }
    words
}

/// Put the first and last word of every stretch of speech on its edges, as v2 did
/// (`snapWordBoundaries.ts`). The engine starts a word at the end of the one before
/// it, so the first word after a pause covers the whole pause.
pub fn anchor_words_on_speech(words: Vec<SttWordSegment>, speech: &[SttVadSegment]) -> Vec<SttWordSegment> {
    let inside = |t: f64| speech.iter().any(|v| v.start_sec <= t && t < v.end_sec + TAIL_SEC);
    // Only the start is stretched, unless the end is in a pause.
    let anchors: Vec<_> = words
        .iter()
        .map(|w| if !inside(w.end_sec) && inside(w.start_sec) { w.start_sec } else { w.end_sec })
        .collect();
    anchor_words(words, &anchors, speech)
}

/// `anchors` gives, for each word, a time that is certainly inside it.
fn anchor_words(mut words: Vec<SttWordSegment>, anchors: &[f64], speech: &[SttVadSegment]) -> Vec<SttWordSegment> {
    let spoken: Vec<bool> = words.iter().map(|w| w.text.chars().any(char::is_alphanumeric)).collect();
    let mut speech: Vec<_> = speech.iter().copied().filter(|v| v.end_sec > v.start_sec).collect();
    speech.sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    let mut next = 0;
    for (i, stretch) in speech.iter().enumerate() {
        let from = next;
        let onset = speech.get(i + 1).map_or(f64::INFINITY, |v| v.start_sec);
        let until = (stretch.end_sec + TAIL_SEC).min(onset);
        while next < words.len() && anchors[next] < until {
            next += 1;
        }
        // The last word of a sentence may be found in the pause after it (#948).
        let first = (next..words.len()).find(|k| spoken[*k]).unwrap_or(words.len());
        let end = (first + 1..words.len()).find(|k| spoken[*k]).unwrap_or(words.len());
        if onset.is_finite()
            && first < words.len()
            && anchors[first] < onset
            && spoken[from..next].contains(&true)
            && words[first..end].iter().any(|w| w.text.contains(['.', '!', '?', '…', '。', '！', '？']))
        {
            next = end;
        }
        let Some(first) = (from..next).find(|k| spoken[*k]) else { continue };
        let last = (from..next).rfind(|k| spoken[*k]).unwrap_or(first);
        // Further than that from the edge, a word is missing between the two.
        if words[first].start_sec - stretch.start_sec <= MAX_ANCHOR_SEC {
            words[first].start_sec = stretch.start_sec;
            words[first].end_sec = words[first].end_sec.max(stretch.start_sec + MIN_WORD_SEC);
            for word in words[..first].iter_mut().rev().take_while(|w| w.end_sec > stretch.start_sec) {
                word.end_sec = stretch.start_sec;
                word.start_sec = word.start_sec.min(stretch.start_sec);
            }
        }
        if stretch.end_sec - words[last].end_sec <= MAX_ANCHOR_SEC {
            words[last].end_sec = stretch.end_sec.max(words[last].start_sec + MIN_WORD_SEC);
            for word in &mut words[last + 1..next] {
                word.start_sec = stretch.end_sec;
                word.end_sec = stretch.end_sec;
            }
        }
    }
    own_words(words, None)
}

/// Where the voice is in a 16 kHz mono recording. Pauses are at least 0.3 s long. A steady
/// room noise or a hiss under the voice does not hide them, music as loud as the voice does.
pub fn speech_in(pcm: &[f32]) -> Vec<(f64, f64)> {
    const HOP: usize = 320;
    const PAUSE: usize = 15;
    let level: Vec<f32> = pcm
        .chunks(HOP)
        .map(|b| 10. * (b.iter().map(|s| s * s).sum::<f32>() / b.len() as f32).max(1e-12).log10())
        .collect();
    let mut sorted = level.clone();
    sorted.sort_by(f32::total_cmp);
    let at = |percent: usize| sorted.get(sorted.len() * percent / 100).copied().unwrap_or(-120.);
    // 27 dB under the voice, or just over the noise of the room when it is louder than that.
    let (noise, voice) = (at(10), at(98));
    if voice < -80. {
        return Vec::new();
    }
    let heard = (noise + 8.).min(voice - 14.).max(voice - 27.);
    let mut out: Vec<(usize, usize)> = Vec::new();
    for i in (0..level.len()).filter(|i| level[*i] > heard) {
        match out.last_mut() {
            Some(run) if i < run.1 + PAUSE => run.1 = i + 1,
            _ => out.push((i, i + 1)),
        }
    }
    // A click in a pause is not a word.
    out.retain(|(a, b)| b - a >= 3);
    let time = |i: usize| i as f64 * HOP as f64 / 16_000.;
    out.into_iter().map(|(a, b)| (time(a), time(b))).collect()
}

/// What was heard in the sounds of a project, by their path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Voices {
    /// For its `voice_spans`.
    pub spans: BTreeMap<String, Vec<(f64, f64)>>,
    /// For its `spoken_voices`.
    pub words: BTreeMap<String, crate::narration::recording::Spoken>,
}

/// Keep what was heard, and put the words where they are said. A generated voice moves its
/// words only the first time: after that they are edited like any others.
pub fn learn(doc: &mut AxcutDocument, heard: Voices) -> bool {
    doc.voice_spans.extend(heard.spans);
    let mut any = follow_voice(doc);
    for (path, spoken) in heard.words {
        if !doc.spoken_voices.contains_key(&path) {
            any |= crate::narration::recording::follow_known_voice(doc, &path, &spoken);
            doc.spoken_voices.insert(path, spoken);
        }
    }
    any
}

/// The part of a word in the voice. A word covering a pause was said on the side that has more of it.
fn said_in(voice: &[(f64, f64)], (start, end): (f64, f64)) -> (f64, f64) {
    voice
        .iter()
        .map(|v| (start.max(v.0), end.min(v.1)))
        .max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0)))
        .filter(|(start, end)| end - start >= MIN_WORD_SEC)
        .unwrap_or((start, end))
}

/// Every sound of the voice belongs to a word: the first one starts with the voice, each
/// goes on until the next one or the pause. Only the words that were `heard` move.
/// When `bounds` is provided per word (its containing clip's `[source_start_sec, source_end_sec]`),
/// a word never expands past its own clip edge into a trimmed or split neighbor.
fn fill_voice(words: &mut [(f64, f64)], heard: &[bool], voice: &[(f64, f64)]) {
    fill_voice_bounded(words, heard, &vec![None; words.len()], voice);
}

fn fill_voice_bounded(
    words: &mut [(f64, f64)],
    heard: &[bool],
    bounds: &[Option<(f64, f64)>],
    voice: &[(f64, f64)],
) {
    let mut starts: Vec<_> = words.iter().map(|w| w.0).collect();
    let mut ends: Vec<_> = words.iter().map(|w| w.1).collect();
    starts.sort_by(f64::total_cmp);
    ends.sort_by(f64::total_cmp);
    for ((word, _), bound) in words
        .iter_mut()
        .zip(heard)
        .zip(bounds)
        .filter(|((_, heard), _)| **heard)
    {
        let Some(v) = voice.iter().find(|v| v.0 < word.1 && word.0 < v.1) else { continue };
        let min_v0 = bound.map_or(v.0, |(a, _)| v.0.max(a));
        let max_v1 = bound.map_or(v.1, |(_, b)| v.1.min(b));
        let before = ends.partition_point(|t| *t <= word.0 + 1e-6).checked_sub(1).map_or(0., |i| ends[i]);
        let after = starts.get(starts.partition_point(|t| *t < word.1 - 1e-6)).map_or(max_v1, |t| t.min(max_v1));
        // Further than that, a word is missing between the two.
        if before <= min_v0 && min_v0 < word.0 && word.0 - min_v0 <= MAX_ANCHOR_SEC {
            word.0 = min_v0;
        }
        if word.1 < after && after - word.1 <= MAX_ANCHOR_SEC {
            word.1 = after;
        }
    }
}

/// Take the pauses of a voice out of its words, whether it was recorded with the footage,
/// from the Transcript tab or generated.
pub fn follow_sound(words: &mut [(f64, f64)], voice: &[(f64, f64)]) {
    words.iter_mut().for_each(|w| *w = said_in(voice, *w));
    fill_voice(words, &vec![true; words.len()], voice);
}

/// The sound says where the silence is, never the transcription: take the pauses of
/// `voice_spans` out of the recorded words, and leave no voice in the free time after them.
/// A word that was written or corrected keeps its time. Call it whenever words come from elsewhere.
pub fn follow_voice(doc: &mut AxcutDocument) -> bool {
    let mut any = false;
    for camera in doc.assets.iter_mut().filter_map(|a| a.camera_track.as_mut()) {
        any |= camera.join_camera();
    }
    for tr in &mut doc.transcripts {
        let Some(asset) = doc.assets.iter().find(|a| a.id == tr.asset_id) else { continue };
        let Some(voice) = doc.voice_spans.get(asset.effective_audio_source_path()) else { continue };
        let mut changed = false;
        let mut trim = |word: &mut AxcutWord| {
            let said = said_in(voice, (word.start_sec, word.end_sec));
            changed |= said != (word.start_sec, word.end_sec);
            (word.start_sec, word.end_sec) = said;
        };
        tr.words.iter_mut().filter(|w| w.source == Some(WordSource::Asr)).for_each(&mut trim);
        let clips = &mut doc.timeline.clips;
        for erased in &mut doc.timeline.erased_narration {
            if clips.iter().any(|c| c.id == erased.clip_id && c.asset_id == tr.asset_id) {
                trim(&mut erased.word);
            }
        }
        // Erasing the words then leaves no voice behind.
        let clip_spans: Vec<(f64, f64)> = clips
            .iter()
            .filter(|c| c.asset_id == tr.asset_id)
            .map(|c| (c.source_start_sec, c.resolved_source_end_sec()))
            .collect();
        let gone = doc.timeline.erased_narration.iter_mut()
            .filter(|e| clips.iter().any(|c| c.id == e.clip_id && c.asset_id == tr.asset_id));
        let mut words: Vec<_> = tr.words.iter_mut().chain(gone.map(|e| &mut e.word)).collect();
        let mut times: Vec<_> = words.iter().map(|w| (w.start_sec, w.end_sec)).collect();
        let heard: Vec<_> = words.iter().map(|w| w.source == Some(WordSource::Asr)).collect();
        let bounds: Vec<Option<(f64, f64)>> = times
            .iter()
            .map(|&(s, e)| {
                let mid = 0.5 * (s + e);
                clip_spans.iter().copied().find(|&(a, b)| mid >= a && mid < b)
            })
            .collect();
        fill_voice_bounded(&mut times, &heard, &bounds, voice);
        for (word, time) in words.iter_mut().zip(times) {
            changed |= time != (word.start_sec, word.end_sec);
            (word.start_sec, word.end_sec) = time;
        }
        if !changed {
            continue;
        }
        any = true;
        for seg in &mut tr.segments {
            let mut said = tr.words.iter().filter(|w| w.segment_id == seg.id);
            if let Some(first) = said.next() {
                (seg.start_sec, seg.end_sec) = (first.start_sec, said.next_back().unwrap_or(first).end_sec);
            }
        }
        for clip in clips.iter_mut().filter(|c| c.asset_id == tr.asset_id) {
            crate::timeline::sync_clip_words(clip, tr);
        }
        if doc.transcript.as_ref().is_some_and(|t| t.asset_id == tr.asset_id) {
            doc.transcript = Some(tr.clone());
        }
    }
    any
}

fn round_ms(sec: f64) -> f64 {
    (sec * 1000.0).round() / 1000.0
}

// ---------------------------------------------------------------------------
// `whisper-stt-server` HTTP & Process Client Contract (`whisperServer.ts`)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhisperServerConfig {
    pub binary_path: PathBuf,
    pub model_path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vad_model_path: Option<PathBuf>,
    pub host: String,
    pub port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    #[serde(default)]
    pub no_gpu: bool,
}

impl WhisperServerConfig {
    pub fn base_url(&self) -> String {
        format!("http://{}:{}", self.host, self.port)
    }

    /// CLI arguments matching `electron/stt/whisperServer.ts` server launch contract.
    pub fn build_spawn_args(&self) -> Vec<String> {
        let mut args = vec![
            "--model".to_string(),
            self.model_path.to_string_lossy().into_owned(),
            "--host".to_string(),
            self.host.clone(),
            "--port".to_string(),
            self.port.to_string(),
        ];
        if let Some(vad) = &self.vad_model_path {
            args.push("--vad-model".to_string());
            args.push(vad.to_string_lossy().into_owned());
        }
        if let Some(threads) = self.threads {
            args.push("--threads".to_string());
            args.push(threads.to_string());
        }
        if self.no_gpu {
            args.push("--cpu".to_string());
        }
        args
    }
}

/// Complete 101-entry Whisper language catalog (`auto` + 100 ISO 639 codes supported by Whisper ggml),
/// matching `electron/stt` + `src/lib/ai-edition/languageLabels.ts`.
pub const WHISPER_LANGUAGES: &[(&str, &str)] = &[
    ("auto", "Auto-detect"),
    ("af", "Afrikaans"),
    ("sq", "Albanian"),
    ("am", "Amharic"),
    ("ar", "Arabic"),
    ("hy", "Armenian"),
    ("as", "Assamese"),
    ("az", "Azerbaijani"),
    ("ba", "Bashkir"),
    ("eu", "Basque"),
    ("be", "Belarusian"),
    ("bn", "Bengali"),
    ("bs", "Bosnian"),
    ("br", "Breton"),
    ("bg", "Bulgarian"),
    ("yue", "Cantonese"),
    ("ca", "Catalan"),
    ("zh", "Chinese"),
    ("hr", "Croatian"),
    ("cs", "Czech"),
    ("da", "Danish"),
    ("nl", "Dutch"),
    ("en", "English"),
    ("et", "Estonian"),
    ("fo", "Faroese"),
    ("fi", "Finnish"),
    ("fr", "French"),
    ("gl", "Galician"),
    ("ka", "Georgian"),
    ("de", "German"),
    ("el", "Greek"),
    ("gu", "Gujarati"),
    ("ht", "Haitian Creole"),
    ("ha", "Hausa"),
    ("haw", "Hawaiian"),
    ("he", "Hebrew"),
    ("hi", "Hindi"),
    ("hu", "Hungarian"),
    ("is", "Icelandic"),
    ("id", "Indonesian"),
    ("it", "Italian"),
    ("ja", "Japanese"),
    ("jw", "Javanese"),
    ("kn", "Kannada"),
    ("kk", "Kazakh"),
    ("km", "Khmer"),
    ("ko", "Korean"),
    ("lo", "Lao"),
    ("la", "Latin"),
    ("lv", "Latvian"),
    ("ln", "Lingala"),
    ("lt", "Lithuanian"),
    ("lb", "Luxembourgish"),
    ("mk", "Macedonian"),
    ("mg", "Malagasy"),
    ("ms", "Malay"),
    ("ml", "Malayalam"),
    ("mt", "Maltese"),
    ("mi", "Maori"),
    ("mr", "Marathi"),
    ("mn", "Mongolian"),
    ("my", "Myanmar"),
    ("ne", "Nepali"),
    ("no", "Norwegian"),
    ("nn", "Nynorsk"),
    ("oc", "Occitan"),
    ("ps", "Pashto"),
    ("fa", "Persian"),
    ("pl", "Polish"),
    ("pt", "Portuguese"),
    ("pa", "Punjabi"),
    ("ro", "Romanian"),
    ("ru", "Russian"),
    ("sa", "Sanskrit"),
    ("gd", "Scottish Gaelic"),
    ("sr", "Serbian"),
    ("sn", "Shona"),
    ("sd", "Sindhi"),
    ("si", "Sinhala"),
    ("sk", "Slovak"),
    ("sl", "Slovenian"),
    ("so", "Somali"),
    ("es", "Spanish"),
    ("su", "Sundanese"),
    ("sw", "Swahili"),
    ("sv", "Swedish"),
    ("tl", "Tagalog"),
    ("tg", "Tajik"),
    ("ta", "Tamil"),
    ("tt", "Tatar"),
    ("te", "Telugu"),
    ("th", "Thai"),
    ("bo", "Tibetan"),
    ("tr", "Turkish"),
    ("tk", "Turkmen"),
    ("uk", "Ukrainian"),
    ("ur", "Urdu"),
    ("uz", "Uzbek"),
    ("vi", "Vietnamese"),
    ("cy", "Welsh"),
    ("yi", "Yiddish"),
    ("yo", "Yoruba"),
];

/// Time span for chunked local Whisper transcription (`STT-7`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AudioChunkSpan {
    pub start_sec: f64,
    pub end_sec: f64,
}

/// Partition an audio timeline of `duration_sec` into sequential chunks up to `max_chunk_sec`
/// (default 90s) so long clips stream incremental progress and can be cancelled cleanly between chunks.
pub fn plan_audio_chunks(duration_sec: f64, max_chunk_sec: f64) -> Vec<AudioChunkSpan> {
    if !duration_sec.is_finite() || duration_sec <= 0.0 {
        return Vec::new();
    }
    let chunk_len = if max_chunk_sec.is_finite() && max_chunk_sec >= 5.0 {
        max_chunk_sec
    } else {
        90.0
    };
    if duration_sec <= chunk_len * 1.15 {
        return vec![AudioChunkSpan {
            start_sec: 0.0,
            end_sec: duration_sec,
        }];
    }
    let mut out = Vec::new();
    let mut t = 0.0_f64;
    while t < duration_sec - 0.05 {
        let end = (t + chunk_len).min(duration_sec);
        out.push(AudioChunkSpan {
            start_sec: t,
            end_sec: end,
        });
        t = end;
    }
    out
}

/// Preserve user-edited words (`original_text.is_some()`) across re-transcription by matching
/// overlapping word timestamps (`STT-7`, `manual-e2e-checklist.md:502`).
pub fn merge_preserved_word_edits(old_tr: &AxcutTranscript, new_tr: &mut AxcutTranscript) -> usize {
    let edited: Vec<_> = old_tr
        .words
        .iter()
        .filter(|w| w.original_text.is_some() && !w.text.trim().is_empty())
        .collect();
    if edited.is_empty() || new_tr.words.is_empty() {
        return 0;
    }
    let mut preserved = 0usize;
    for old_w in edited {
        let old_mid = (old_w.start_sec + old_w.end_sec) * 0.5;
        let best_idx = new_tr
            .words
            .iter()
            .enumerate()
            .filter_map(|(i, nw)| {
                let overlap = (nw.end_sec.min(old_w.end_sec) - nw.start_sec.max(old_w.start_sec)).max(0.0);
                let dist = ((nw.start_sec + nw.end_sec) * 0.5 - old_mid).abs();
                if overlap > 0.02 || dist <= 0.25 {
                    Some((i, dist))
                } else {
                    None
                }
            })
            .min_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(i, _)| i);
        if let Some(idx) = best_idx {
            let nw = &mut new_tr.words[idx];
            if nw.text != old_w.text {
                if nw.original_text.is_none() {
                    nw.original_text = Some(nw.text.clone());
                }
                nw.text = old_w.text.clone();
                preserved += 1;
            }
        }
    }
    if preserved > 0 {
        for seg in &mut new_tr.segments {
            let mut texts = Vec::with_capacity(seg.word_ids.len());
            for wid in &seg.word_ids {
                if let Some(w) = new_tr.words.iter().find(|w| &w.id == wid) {
                    texts.push(w.text.as_str());
                }
            }
            if !texts.is_empty() {
                seg.text = texts.join(" ");
            }
        }
    }
    preserved
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhisperWordJson {
    #[serde(default)]
    pub word: String,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default, alias = "p")]
    pub probability: Option<f64>,
    /// End of the word's first token. It tells which stretch of speech owns the word.
    #[serde(default)]
    pub anchor: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhisperSegmentJson {
    #[serde(default)]
    pub id: Option<u64>,
    #[serde(default)]
    pub start: f64,
    #[serde(default)]
    pub end: f64,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub words: Vec<WhisperWordJson>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WhisperInferenceJson {
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub segments: Vec<WhisperSegmentJson>,
    /// The helper calls it `speech`.
    #[serde(default, alias = "speech")]
    pub vad_segments: Vec<SttVadSegment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmissionsRegionJson {
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub frame_stride_sec: f64,
    #[serde(default)]
    pub vocab: Vec<String>,
    #[serde(default)]
    pub log_probs: Vec<Vec<f32>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EmissionsJson {
    #[serde(default)]
    pub regions: Vec<EmissionsRegionJson>,
}

/// Format glossary prompt per `#1023`: frame as `"Glossary: <terms>."` so Whisper
/// does not treat bare vocabulary words as already-spoken prefix context.
pub fn format_whisper_glossary_prompt(prompt: Option<&str>) -> Option<String> {
    let trimmed = prompt?.trim().trim_end_matches('.');
    if trimmed.is_empty() {
        None
    } else {
        Some(format!("Glossary: {trimmed}."))
    }
}

/// Transport abstraction for `whisper-stt-server` HTTP endpoints (`/inference`, `/emissions`).
pub trait SttTransport {
    fn infer(
        &self,
        wav_bytes: &[u8],
        wav_filename: &str,
        language: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<WhisperInferenceJson>;

    fn emissions(
        &self,
        wav_bytes: &[u8],
        wav_filename: &str,
        aligner_model_path: &Path,
        regions: &[(f64, f64)],
    ) -> Result<EmissionsJson>;
}

/// Loopback TCP HTTP/1.1 multipart client for `whisper-stt-server`.
#[derive(Debug, Clone)]
pub struct TcpWhisperTransport {
    pub host: String,
    pub port: u16,
    pub timeout: Duration,
}

impl TcpWhisperTransport {
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        Self {
            host: host.into(),
            port,
            timeout: Duration::from_secs(120),
        }
    }

    fn post_multipart(&self, path: &str, fields: &[(&str, &str)], file_field: (&str, &str, &[u8])) -> Result<String> {
        let boundary = "----openscreen-stt-boundary-7f3a9c";
        let mut body = Vec::new();
        for (k, v) in fields {
            body.extend_from_slice(
                format!(
                    "--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n"
                )
                .as_bytes(),
            );
        }
        let (field_name, filename, file_bytes) = file_field;
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"{field_name}\"; filename=\"{filename}\"\r\nContent-Type: audio/wav\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(file_bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

        let addr = format!("{}:{}", self.host, self.port);
        let sock_addr = addr
            .to_socket_addrs()
            .with_context(|| format!("failed to resolve whisper-stt-server address {addr}"))?
            .next()
            .with_context(|| format!("no socket address for {addr}"))?;
        let mut stream = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(2))
            .with_context(|| format!("failed to connect to whisper-stt-server at {addr}"))?;
        stream.set_read_timeout(Some(self.timeout))?;
        stream.set_write_timeout(Some(self.timeout))?;

        let header = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        stream.write_all(header.as_bytes())?;
        stream.write_all(&body)?;
        stream.flush()?;

        let mut raw_resp = Vec::new();
        stream.read_to_end(&mut raw_resp)?;
        let Some(hdr_end) = raw_resp.windows(4).position(|w| w == b"\r\n\r\n") else {
            bail!("malformed HTTP response from whisper-stt-server");
        };
        let head = String::from_utf8_lossy(&raw_resp[..hdr_end]);
        let body_bytes = &raw_resp[hdr_end + 4..];
        let status_line = head.lines().next().unwrap_or("");
        let status_code: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        if !(200..300).contains(&status_code) {
            let err_txt = String::from_utf8_lossy(body_bytes);
            bail!("whisper-stt-server {path} HTTP {status_code}: {err_txt}");
        }
        decode_http_body_bytes(&head, body_bytes)
    }
}

/// Decode raw HTTP response body bytes, handling `Transfer-Encoding: chunked` strictly at byte
/// boundaries BEFORE UTF-8 decoding so multi-byte characters (e.g. French `éàçôœ`) split across
/// HTTP chunks NEVER panic (`STT-1`).
pub fn decode_http_body_bytes(head: &str, body: &[u8]) -> Result<String> {
    let is_chunked = head.lines().any(|line| {
        let mut parts = line.splitn(2, ':');
        matches!(
            (parts.next(), parts.next()),
            (Some(k), Some(v))
                if k.trim().eq_ignore_ascii_case("transfer-encoding")
                    && v.to_ascii_lowercase().contains("chunked")
        )
    });
    if !is_chunked {
        return Ok(String::from_utf8_lossy(body).into_owned());
    }
    let mut out: Vec<u8> = Vec::with_capacity(body.len());
    let mut rest = body;
    while !rest.is_empty() {
        let Some(crlf_pos) = rest.windows(2).position(|w| w == b"\r\n") else {
            break;
        };
        let size_line = String::from_utf8_lossy(&rest[..crlf_pos]);
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let size = usize::from_str_radix(size_hex, 16)
            .with_context(|| format!("invalid chunked hex size `{size_hex}`"))?;
        let after = &rest[crlf_pos + 2..];
        if size == 0 {
            break;
        }
        if after.len() < size {
            bail!("truncated chunked HTTP response");
        }
        out.extend_from_slice(&after[..size]);
        let tail = &after[size..];
        rest = tail.strip_prefix(b"\r\n").unwrap_or(tail);
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

impl SttTransport for TcpWhisperTransport {
    fn infer(
        &self,
        wav_bytes: &[u8],
        wav_filename: &str,
        language: Option<&str>,
        prompt: Option<&str>,
    ) -> Result<WhisperInferenceJson> {
        let lang = match language {
            Some(l) if !l.trim().is_empty() && l != "auto" => l,
            _ => "auto",
        };
        let glossary = format_whisper_glossary_prompt(prompt);
        let mut fields = vec![("response_format", "verbose_json"), ("language", lang)];
        if let Some(ref g) = glossary {
            fields.push(("prompt", g.as_str()));
        }
        let json = self.post_multipart("/inference", &fields, ("file", wav_filename, wav_bytes))?;
        serde_json::from_str(&json).context("invalid /inference JSON from whisper-stt-server")
    }

    fn emissions(
        &self,
        wav_bytes: &[u8],
        wav_filename: &str,
        aligner_model_path: &Path,
        regions: &[(f64, f64)],
    ) -> Result<EmissionsJson> {
        let model_str = aligner_model_path.to_string_lossy();
        let regions_json = serde_json::to_string(regions)?;
        let fields = vec![
            ("model", model_str.as_ref()),
            ("regions", regions_json.as_str()),
        ];
        let json =
            self.post_multipart("/emissions", &fields, ("file", wav_filename, wav_bytes))?;
        serde_json::from_str(&json).context("invalid /emissions JSON from whisper-stt-server")
    }
}

/// Convert raw `WhisperInferenceJson` into aligned, VAD-filtered `SttTranscribeResponse`.
pub fn normalize_whisper_inference(
    asset_path: PathBuf,
    backend: SttBackend,
    raw: WhisperInferenceJson,
    vad_override: Option<&[SttVadSegment]>,
    duration_sec: Option<f64>,
    timing: SttTiming,
) -> SttTranscribeResponse {
    let vad_segments = vad_override
        .map(|v| v.to_vec())
        .unwrap_or_else(|| raw.vad_segments.clone());

    let mut phrase_segments = Vec::new();
    let mut seg_counter = 0usize;

    // A pause often falls between two segments, so words are placed all together.
    let mut words = Vec::new();
    let mut anchors = HashMap::new();
    for seg in &raw.segments {
        for w in seg.words.iter().filter(|w| !w.word.trim().is_empty()) {
            let id = format!("w_{}", words.len() + 1);
            if let Some(anchor) = w.anchor {
                anchors.insert(id.clone(), anchor);
            }
            words.push(SttWordSegment {
                id,
                text: w.word.trim().to_string(),
                start_sec: w.start,
                end_sec: w.end,
                confidence: w.probability,
            });
        }
    }
    words = own_words(words, duration_sec);
    let known: Vec<f64> = words.iter().filter_map(|w| anchors.get(&w.id).copied()).collect();
    words = if known.len() == words.len() {
        anchor_words(words, &known, &vad_segments)
    } else {
        anchor_words_on_speech(words, &vad_segments)
    };
    let mut words = words.into_iter();
    for seg in raw.segments {
        seg_counter += 1;
        let count = seg.words.iter().filter(|w| !w.word.trim().is_empty()).count();
        let words: Vec<_> = words.by_ref().take(count).collect();
        phrase_segments.push(SttPhraseSegment {
            id: format!("seg_{seg_counter}"),
            start_sec: words.first().map(|w| w.start_sec).unwrap_or(seg.start),
            end_sec: words.last().map(|w| w.end_sec).unwrap_or(seg.end),
            text: seg.text.trim().to_string(),
            words,
            confidence: None,
        });
    }

    let filtered = filter_segments_by_vad(&phrase_segments, &vad_segments, 0.15);

    SttTranscribeResponse {
        asset_path,
        backend,
        detected_language: raw.language,
        segments: filtered,
        vad_segments,
        timing,
    }
}

/// Build an index of `assetId -> hasTranscript` style status flags from transcription metadata.
pub fn parse_backend(value: Option<&str>) -> SttBackend {
    match value {
        Some("whispercpp-metal") => SttBackend::WhispercppMetal,
        Some("whispercpp-vulkan") => SttBackend::WhispercppVulkan,
        Some("whispercpp-cuda") => SttBackend::WhispercppCuda,
        _ => SttBackend::WhispercppCpu,
    }
}

/// Validate that all required local model files exist and match their pinned SHA-256 digests.
pub fn verify_installed_models(models_dir: &Path) -> Result<HashMap<&'static str, bool>> {
    let mut status = HashMap::new();
    for spec in STT_MODELS {
        let p = models_dir.join(spec.cache_dir).join(spec.file);
        let ok = p.is_file() && verify_sha256_file(&p, spec.expected_sha256)?;
        status.insert(spec.id, ok);
    }
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    fn fips_sha256_vectors_and_catalog_metadata() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(verify_sha256_bytes(
            b"abc",
            "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD"
        ));

        let paths = resolve_model_paths(Path::new("/models"));
        assert!(paths.whisper_path.ends_with("ggml-small-q8_0.bin"));
        assert!(paths.vad_path.ends_with("ggml-silero-v6.2.0.bin"));
        assert!(resolve_aligner_path(Path::new("/models"), "fr-FR")
            .unwrap()
            .ends_with("w2v-fr-large-q8_0.gguf"));
        assert!(resolve_aligner_path(Path::new("/models"), "ja").is_none());

        let manifest: serde_json::Value = serde_json::from_str(&model_manifest_json().unwrap()).unwrap();
        assert_eq!(manifest["models"].as_array().unwrap().len(), 2);
        assert_eq!(manifest["ctcAligners"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn all_model_sha256_digests_are_valid_64_char_hex() {
        for spec in STT_MODELS.iter().chain(CTC_ALIGNERS.iter()) {
            assert_eq!(
                spec.expected_sha256.len(),
                64,
                "model {} expected_sha256 must be 64 hex chars, got {} ({})",
                spec.id,
                spec.expected_sha256.len(),
                spec.expected_sha256
            );
            assert!(
                spec.expected_sha256
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "model {} expected_sha256 must be lowercase ASCII hex: {}",
                spec.id,
                spec.expected_sha256
            );
        }
        assert_eq!(
            WHISPER_MODEL.expected_sha256,
            "49c8fb02b65e6049d5fa6c04f81f53b867b5ec9540406812c643f177317f779f"
        );
    }

    #[test]
    fn vad_filtering_and_word_boundary_snapping() {
        let vad = vec![SttVadSegment {
            start_sec: 1.0,
            end_sec: 2.5,
        }];
        let raw = WhisperInferenceJson {
            text: "Hello world ghost".into(),
            language: Some("en".into()),
            segments: vec![
                WhisperSegmentJson {
                    id: Some(0),
                    start: 0.4,
                    end: 3.1,
                    text: "Hello world".into(),
                    words: vec![
                        WhisperWordJson {
                            word: "Hello".into(),
                            start: 0.4,
                            end: 1.4,
                            probability: Some(0.95),
                            anchor: None,
                        },
                        WhisperWordJson {
                            word: "world".into(),
                            start: 1.38,
                            end: 3.1,
                            probability: Some(0.91),
                            anchor: None,
                        },
                    ],
                },
                WhisperSegmentJson {
                    id: Some(1),
                    start: 5.0,
                    end: 5.4,
                    text: "Thanks for watching".into(),
                    words: vec![WhisperWordJson {
                        word: "hallucination".into(),
                        start: 5.0,
                        end: 5.4,
                        probability: Some(0.1),
                        anchor: None,
                    }],
                },
            ],
            vad_segments: vad.clone(),
        };

        let resp = normalize_whisper_inference(
            PathBuf::from("demo.mp4"),
            SttBackend::WhispercppCpu,
            raw,
            None,
            Some(6.0),
            SttTiming::default(),
        );
        // Hallucinated segment at 5.0-5.4 outside VAD [1.0, 2.5] is dropped.
        assert_eq!(resp.segments.len(), 1);
        let words = &resp.segments[0].words;
        assert_eq!(words.len(), 2);
        // "Hello" leading silence (0.4 -> 1.0) snapped onto VAD start 1.0.
        assert!((words[0].start_sec - 1.0).abs() < 1e-6);
        // Overlapping start 1.38 clamped after words[0].end_sec = 1.4.
        assert!(words[1].start_sec >= words[0].end_sec);
        // Trailing silence 3.1 clamped to the end of the speech.
        assert!((words[1].end_sec - 2.5).abs() < 1e-6);
    }

    #[test]
    fn a_pause_is_never_inside_the_word_that_follows_it() {
        // The helper's own reply for a real recording, pauses of 2.3 s, 1.7 s and 0.4 s.
        let raw: WhisperInferenceJson = serde_json::from_str(
            r#"{"language":"fr","segments":[{"start":4.3,"end":10.19,"text":"","words":[
              {"word":"l'enregistrement.","start":4.38,"end":5.16,"anchor":4.4},
              {"word":"Donc","start":5.16,"end":7.69,"anchor":7.69},
              {"word":"transcript,","start":9.55,"end":10.19,"anchor":9.7}]},
              {"start":10.19,"end":17.27,"text":"","words":[
              {"word":"et","start":10.19,"end":12.1,"anchor":12.1},
              {"word":"ou","start":15.58,"end":15.72,"anchor":15.72},
              {"word":"alors","start":15.72,"end":16.37,"anchor":16.3}]}],
              "speech":[{"start":1.86,"end":5.21},{"start":7.52,"end":10.33},{"start":12.0,"end":15.71},{"start":16.1,"end":17.21}]}"#,
        )
        .unwrap();
        let got = normalize_whisper_inference("a.wav".into(), SttBackend::WhispercppCpu, raw, None, Some(18.13), SttTiming::default());
        let words: Vec<_> = got.segments.iter().flat_map(|s| &s.words).collect();
        let at = |i: usize| (words[i].start_sec, words[i].end_sec);
        assert_eq!(words.len(), 6);
        assert_eq!((at(0), at(1)), ((4.38, 5.21), (7.52, 7.69)));
        assert_eq!((at(2), at(3)), ((9.55, 10.33), (12.0, 12.1)));
        assert_eq!((at(4), at(5)), ((15.58, 15.71), (16.1, 17.21)));

        // The sound alone finds the same pause, also over the noise of a room. Not under loud music.
        let tone = |quiet: f32| -> Vec<f32> {
            (0..48_000)
                .map(|i| if (16_000..32_000).contains(&i) { quiet } else { 0.2 } * (i as f32 * 0.3).sin())
                .collect()
        };
        let found = speech_in(&tone(0.0005));
        assert_eq!(found.len(), 2);
        assert!((found[0].1 - 1.).abs() < 0.03 && (found[1].0 - 2.).abs() < 0.03, "{found:?}");
        assert_eq!(speech_in(&tone(0.02)).len(), 2);
        assert_eq!(speech_in(&tone(0.1)).len(), 1);
        assert!(speech_in(&[0.; 16_000]).is_empty());
    }

    #[test]
    fn whisper_glossary_prompt_and_tcp_http_client() {
        assert_eq!(
            format_whisper_glossary_prompt(Some("  OpenScreen, WGSL.. ")).as_deref(),
            Some("Glossary: OpenScreen, WGSL.")
        );
        assert_eq!(format_whisper_glossary_prompt(Some("   ")), None);

        // Spin up a one-shot loopback server mocking `whisper-stt-server /inference`.
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(sock.try_clone().unwrap());
            let mut content_length = 0usize;
            let mut req_head = String::new();
            loop {
                let mut line = String::new();
                let n = std::io::BufRead::read_line(&mut reader, &mut line).unwrap();
                if n == 0 || line == "\r\n" || line == "\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim().eq_ignore_ascii_case("content-length") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                }
                req_head.push_str(&line);
            }
            let mut body_buf = vec![0u8; content_length];
            reader.read_exact(&mut body_buf).unwrap();
            let req_body = String::from_utf8_lossy(&body_buf);
            assert!(req_head.starts_with("POST /inference HTTP/1.1"));
            assert!(req_body.contains("Glossary: OpenScreen."));
            let payload = r#"{"text":"Hello OpenScreen","language":"en","segments":[]}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
                payload.len(),
                payload
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });

        let client = TcpWhisperTransport::new("127.0.0.1", port);
        let parsed = client
            .infer(b"RIFFdemo", "sample.wav", Some("en"), Some("OpenScreen"))
            .unwrap();
        assert_eq!(parsed.language.as_deref(), Some("en"));
        assert_eq!(parsed.text, "Hello OpenScreen");
        handle.join().unwrap();
    }

    #[test]
    fn chunked_utf8_french_accents_and_whisper_cli_flags_and_101_languages() {
        // STT-1: multi-byte French UTF-8 split across HTTP chunk boundary must NEVER panic!
        let french_json = r#"{"text":"Écoutez ça : où est l'œuvre d'été ?","language":"fr","segments":[]}"#;
        let bytes = french_json.as_bytes();
        // Split right inside the 2-byte UTF-8 sequence of 'É' (0xC3 0x89) at index 10!
        let split_at = bytes.iter().position(|&b| b == 0xC3).expect("utf8 lead byte") + 1;
        let c1 = &bytes[..split_at];
        let c2 = &bytes[split_at..];
        let mut wire = Vec::new();
        wire.extend_from_slice(format!("{:x}\r\n", c1.len()).as_bytes());
        wire.extend_from_slice(c1);
        wire.extend_from_slice(b"\r\n");
        wire.extend_from_slice(format!("{:x}\r\n", c2.len()).as_bytes());
        wire.extend_from_slice(c2);
        wire.extend_from_slice(b"\r\n0\r\n\r\n");

        let decoded = decode_http_body_bytes(
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked",
            &wire,
        )
        .expect("chunked UTF-8 decode must succeed");
        assert_eq!(decoded, french_json);

        // STT-4: WhisperServerConfig emits --model and --cpu (never -m or --no-gpu)
        let cfg = WhisperServerConfig {
            binary_path: PathBuf::from("whisper-stt-server.exe"),
            model_path: PathBuf::from("ggml-small-q8_0.bin"),
            vad_model_path: Some(PathBuf::from("ggml-silero-v6.2.0.bin")),
            host: "127.0.0.1".into(),
            port: 19999,
            threads: Some(4),
            no_gpu: true,
        };
        let args = cfg.build_spawn_args();
        assert!(args.contains(&"--model".to_string()));
        assert!(!args.contains(&"-m".to_string()));
        assert!(args.contains(&"--vad-model".to_string()));
        assert!(args.contains(&"--cpu".to_string()));
        assert!(!args.contains(&"--no-gpu".to_string()));

        // STT-8: 101 Whisper languages (`auto` + 100 ISO languages)
        assert_eq!(WHISPER_LANGUAGES.len(), 102);
        assert_eq!(WHISPER_LANGUAGES[0].0, "auto");
        let unique_codes: std::collections::HashSet<&str> =
            WHISPER_LANGUAGES.iter().map(|(c, _)| *c).collect();
        assert_eq!(unique_codes.len(), WHISPER_LANGUAGES.len());
        assert!(WHISPER_LANGUAGES.iter().any(|(c, _)| *c == "fr"));
        assert!(WHISPER_LANGUAGES.iter().any(|(c, _)| *c == "yue"));

        // STT-7: chunk planning
        let chunks = plan_audio_chunks(215.0, 90.0);
        assert_eq!(chunks.len(), 3);
        assert!((chunks[2].end_sec - 215.0).abs() < 1e-6);
    }

    #[test]
    fn follow_voice_never_pulls_next_word_before_split_clip_start_ts30() {
        // TS-30: Recording a longer take over a selection ("Cat Dog") splits the clip at the
        // start of "Bird," (2.03s) and isolates the left half. Re-running follow_voice must
        // never stretch "Bird," back to the voice span onset (1.50s) before clip.source_start_sec.
        let mut doc = crate::document::migrate_v2_project_to_axcut_document(
            r#"{"version":2,"videoPath":"sample.mp4","duration":6.0}"#,
            "ts30",
            "TS-30",
            "2026-12-24T00:00:00Z",
        )
        .unwrap();
        doc.timeline.clips[0].timeline_end_sec = 6.0;
        doc.timeline.clips[0].source_end_sec = Some(6.0);
        doc.assets[0].duration_sec = Some(6.0);
        let host = doc.timeline.clips[0].asset_id.clone();
        let word = |id: &str, text: &str, a: f64, b: f64| serde_json::json!({
            "id": id, "segmentId": "s1", "text": text,
            "startSec": a, "endSec": b, "source": "asr"
        });
        doc.transcripts = serde_json::from_value(serde_json::json!([{
            "assetId": host,
            "language": "en",
            "segments": [],
            "words": [
                word("w1", "Cat", 1.50, 1.75),
                word("w2", "Dog", 1.75, 2.03),
                word("w3", "Bird,", 2.03, 2.35),
                word("w4", "Fish", 3.50, 4.00)
            ]
        }])).unwrap();
        doc.voice_spans.insert("sample.mp4".into(), vec![(1.50, 2.35), (3.50, 4.00)]);

        let sheet = crate::narration::Sheet::new(&doc);
        let mut editor = crate::narration::Editor::<Option<()>>::default();
        let cat = sheet.pieces.iter().find(|p| sheet.slice(p.range.clone()) == "Cat").unwrap();
        let dog = sheet.pieces.iter().find(|p| sheet.slice(p.range.clone()) == "Dog").unwrap();
        editor.place(&sheet, cat.range.start, false);
        editor.caret = dog.range.end;

        let target = crate::narration::recording::target(&doc, &editor, 2.03).unwrap();
        let heard = [
            crate::narration::recording::Heard { text: "longer".into(), start: 0.1, end: 0.45 },
            crate::narration::recording::Heard { text: "take".into(), start: 0.6, end: 1.5 },
        ];
        crate::narration::Session::new(&mut doc, &mut editor, "en")
            .record_voice(&target, 2.0, &heard, Path::new("take.wav"))
            .unwrap();

        follow_voice(&mut doc);
        let visible: Vec<String> = crate::transcript_ops::build_transcript_words(&doc, "recording")
            .into_iter()
            .map(|w| w.text)
            .collect();
        assert!(
            visible.iter().any(|w| w == "Bird,"),
            "TS-30 regression: 'Bird,' was dropped after follow_voice; visible words: {visible:?}"
        );
        let right_clip = doc.timeline.clips.last().unwrap();
        assert!((right_clip.source_start_sec - 2.03).abs() < 1e-6);
        let right_tr = doc.transcripts.iter().find(|t| t.asset_id == right_clip.asset_id).unwrap();
        let bird = right_tr.words.iter().find(|w| w.text == "Bird,").unwrap();
        assert!(
            bird.start_sec >= right_clip.source_start_sec - 1e-6,
            "Bird start_sec {} was pulled before right clip source_start_sec {}",
            bird.start_sec,
            right_clip.source_start_sec
        );
    }
}

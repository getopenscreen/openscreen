import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { rm, writeFile } from "node:fs/promises";
import os from "node:os";
import path from "node:path";

/**
 * Bridge to Windows.Media.Ocr — the documented, public Windows OCR API —
 * kept as an optional last-resort engine on Windows. Unlike the undocumented
 * Snipping Tool engine (oneocr.dll), this WinRT API is licensed for any app,
 * but its recognizer languages follow the installed OS language packs: a
 * machine without the Vietnamese pack recognizes Vietnamese text through the
 * en-US model and mangles every tone mark, while English comes out exact.
 * Quality therefore degrades gracefully: it only runs after the bundled ONNX,
 * Tesseract, and PaddleOCR engines.
 */

export interface WindowsMediaOcrEngineOptions {
	/** Overrides the PowerShell invocation; returns everything the child wrote. */
	runScript?: (script: string) => Promise<ScriptResult>;
	/** Recognizer language tag (e.g. "vi-VN"); defaults to the user's languages. */
	languageTag?: string;
	timeoutMs?: number;
}

export interface ScriptResult {
	stdout: string;
	stderr: string;
	exitCode: number | null;
}

interface WmoLinePayload {
	text?: unknown;
	box?: { x?: unknown; y?: unknown; width?: unknown; height?: unknown };
}

interface WmoPayload {
	available?: unknown;
	language?: unknown;
	width?: unknown;
	height?: unknown;
	lines?: WmoLinePayload[];
	error?: unknown;
}

export class WindowsMediaOcrUnavailableError extends Error {}

export class WindowsMediaOcrEngine {
	readonly providerId = "windows-media-ocr";

	private readonly runScript: (script: string) => Promise<ScriptResult>;
	private readonly languageTag?: string;
	private readonly timeoutMs: number;

	constructor(options: WindowsMediaOcrEngineOptions = {}) {
		this.runScript = options.runScript ?? defaultScriptRunner;
		this.languageTag = options.languageTag;
		this.timeoutMs = options.timeoutMs ?? 120_000;
	}

	async recognize(image: Buffer): Promise<{ blocks: unknown[] }> {
		const tempPath = path.join(os.tmpdir(), `openscreen-wmo-${randomUUID()}.png`);
		await writeFile(tempPath, image);
		try {
			const script = buildScript(tempPath, this.languageTag);
			const result = await withTimeout(this.runScript(script), this.timeoutMs);
			const payload = parsePayload(result);
			if (!payload.available) {
				const detail = typeof payload.error === "string" ? `: ${payload.error}` : "";
				throw new WindowsMediaOcrUnavailableError(
					`Windows.Media.Ocr is not usable on this machine${detail}`,
				);
			}
			return { blocks: extractBlocks(payload) };
		} finally {
			await rm(tempPath, { force: true }).catch(() => undefined);
		}
	}

	async dispose(): Promise<void> {
		// Nothing to release: each recognition is an isolated PowerShell child.
	}
}

function buildScript(imagePath: string, languageTag?: string): string {
	const escaped = imagePath.replace(/'/g, "''");
	const language = languageTag ? `'${languageTag.replace(/'/g, "''")}'` : "$null";
	return /* powershell */ `
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.Ocr.OcrEngine, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Graphics.Imaging.BitmapDecoder, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Storage.Streams.InMemoryRandomAccessStream, Windows.Foundation, ContentType = WindowsRuntime]
$null = [Windows.Storage.Streams.DataWriter, Windows.Foundation, ContentType = WindowsRuntime]
$asTaskGeneric = ([System.WindowsRuntimeSystemExtensions].GetMethods() |
    Where-Object { $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation\`1' })[0]
function Await($WinRtTask, $ResultType) {
    $asTask = $asTaskGeneric.MakeGenericMethod($ResultType)
    $netTask = $asTask.Invoke($null, @($WinRtTask))
    $netTask.Wait(-1) | Out-Null
    $netTask.Result
}
try {
    $tag = ${language}
    $engine = if ($tag) {
        $lang = New-Object Windows.Globalization.Language($tag)
        [Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($lang)
    } else {
        [Windows.Media.Ocr.OcrEngine]::TryCreateFromUserProfileLanguages()
    }
    if ($null -eq $engine) {
        Write-Output (ConvertTo-Json -Compress -InputObject @{ available = $false; error = 'no recognizer for the requested language' })
        exit 0
    }
    $bytes = [System.IO.File]::ReadAllBytes('${escaped}')
    $stream = New-Object Windows.Storage.Streams.InMemoryRandomAccessStream
    $writer = New-Object Windows.Storage.Streams.DataWriter($stream.GetOutputStreamAt(0))
    $writer.WriteBytes($bytes)
    Await ($writer.StoreAsync()) ([UInt32]) | Out-Null
    Await ($writer.FlushAsync()) ([Boolean]) | Out-Null
    $writer.DetachStream() | Out-Null
    $stream.Seek(0)
    $decoder = Await ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
    $bitmap = Await ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
    $result = Await ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
    $lines = @()
    foreach ($line in $result.Lines) {
        $lines += [ordered]@{
            text = $line.Text
            box = [ordered]@{
                x = [double]$line.BoundingBox.X
                y = [double]$line.BoundingBox.Y
                width = [double]$line.BoundingBox.Width
                height = [double]$line.BoundingBox.Height
            }
        }
    }
    $out = [ordered]@{
        available = $true
        language = $engine.RecognizerLanguage.LanguageTag
        width = $bitmap.PixelWidth
        height = $bitmap.PixelHeight
        lines = $lines
    }
    Write-Output (ConvertTo-Json -Compress -Depth 4 -InputObject $out)
} catch {
    Write-Output (ConvertTo-Json -Compress -InputObject @{ available = $false; error = $_.Exception.Message })
}
`;
}

async function defaultScriptRunner(script: string): Promise<ScriptResult> {
	return new Promise((resolve, reject) => {
		const child = spawn(
			"powershell.exe",
			[
				"-NoProfile",
				"-NonInteractive",
				"-ExecutionPolicy",
				"Bypass",
				"-EncodedCommand",
				encodeCommand(script),
			],
			{ windowsHide: true },
		);
		let stdout = "";
		let stderr = "";
		child.stdout.on("data", (chunk) => {
			stdout += chunk;
		});
		child.stderr.on("data", (chunk) => {
			stderr += chunk;
		});
		child.on("error", reject);
		child.on("close", (exitCode) => resolve({ stdout, stderr, exitCode }));
	});
}

/** -EncodedCommand expects the UTF-16LE script encoded as base64. */
function encodeCommand(script: string): string {
	return Buffer.from(script, "utf16le").toString("base64");
}

function withTimeout(promise: Promise<ScriptResult>, timeoutMs: number): Promise<ScriptResult> {
	return new Promise((resolve, reject) => {
		const timer = setTimeout(
			() => reject(new WindowsMediaOcrUnavailableError("timed out")),
			timeoutMs,
		);
		promise.then(
			(value) => {
				clearTimeout(timer);
				resolve(value);
			},
			(error) => {
				clearTimeout(timer);
				reject(error);
			},
		);
	});
}

function parsePayload(result: ScriptResult): WmoPayload {
	const raw = result.stdout.trim();
	if (!raw) {
		const detail = result.stderr.trim().split(/\r?\n/)[0] ?? "";
		throw new WindowsMediaOcrUnavailableError(
			`Windows OCR produced no output${detail ? `: ${detail}` : ""}`,
		);
	}
	try {
		return JSON.parse(raw.split(/\r?\n/).filter(Boolean).pop() ?? "") as WmoPayload;
	} catch {
		throw new WindowsMediaOcrUnavailableError("Windows OCR returned an invalid response.");
	}
}

export function extractBlocks(payload: WmoPayload): unknown[] {
	return (Array.isArray(payload.lines) ? payload.lines : []).flatMap((line) => {
		const text = typeof line.text === "string" ? line.text.trim() : "";
		const box = line.box ?? {};
		const x = toNumber(box.x);
		const y = toNumber(box.y);
		const width = toNumber(box.width);
		const height = toNumber(box.height);
		if (!text || x === null || y === null || width === null || height === null) return [];
		return [{ text, box: { x, y, width, height } }];
	});
}

function toNumber(value: unknown): number | null {
	return typeof value === "number" && Number.isFinite(value) ? value : null;
}

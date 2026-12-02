import { Check, X } from "lucide-react";
import { type CSSProperties, memo, useEffect, useRef } from "react";
import { useAudioLevelMeter } from "../../hooks/useAudioLevelMeter";
import type { CameraDevice } from "../../hooks/useCameraDevices";
import { useCameraPreviewStream } from "../../hooks/useCameraPreviewStream";
import type { MicrophoneDevice } from "../../hooks/useMicrophoneDevices";
import { WEBCAM_QUALITY_IDS, type WebcamQualityId } from "../../hooks/webcamCaptureTarget";
import { RECORDING_GAIN_DB_MAX, RECORDING_GAIN_DB_MIN } from "../../lib/audioMix";
import { Tooltip } from "../ui/tooltip";
import styles from "./LaunchWindow.module.css";

const LEVEL_SEGMENTS = 12;
const LEVEL_SEGMENT_KEYS = Array.from({ length: LEVEL_SEGMENTS }, (_, i) => `segment-${i}`);

export interface HudDeviceSettingsLabels {
	title: string;
	close: string;
	microphone: string;
	camera: string;
	micLevel: string;
	micHint: string;
	micGain: string;
	systemAudio: string;
	systemGain: string;
	noMicrophones: string;
	searching: string;
	noCameras: string;
	cameraUnavailable: string;
	preview: string;
	previewUnavailable: string;
	about: string;
	checkForUpdates: string;
	checkingForUpdates: string;
	cameraQuality: string;
	cameraQualityOptions: Record<WebcamQualityId, string>;
}

/** Segmented input-level bar, driven by the live analyser. */
const LevelMeter = memo(function LevelMeter({ level }: { level: number }) {
	const lit = Math.round((Math.min(100, Math.max(0, level)) / 100) * LEVEL_SEGMENTS);
	return (
		<div className={styles.levelMeter} role="meter" aria-valuenow={Math.round(level)}>
			{LEVEL_SEGMENT_KEYS.map((key, index) => (
				<span
					key={key}
					className={`${styles.levelSegment} ${index < lit ? styles.levelSegmentOn : ""}`}
				/>
			))}
		</div>
	);
});

/** Pre-recording volume trim, in dB. The value rides the recording request;
 *  it does not retune a take already in flight. */
function GainSlider({
	label,
	value,
	onChange,
	testId,
	disabled = false,
}: {
	label: string;
	value: number;
	onChange: (db: number) => void;
	testId: string;
	disabled?: boolean;
}) {
	return (
		<div className={styles.hudModalGainRow}>
			<span className={styles.hudModalMeterLabel}>{label}</span>
			<input
				type="range"
				min={RECORDING_GAIN_DB_MIN}
				max={RECORDING_GAIN_DB_MAX}
				step={1}
				value={value}
				data-testid={testId}
				aria-label={label}
				disabled={disabled}
				onChange={(event) => onChange(Number(event.target.value))}
				style={
					{
						"--slider-pct": `${((value - RECORDING_GAIN_DB_MIN) / (RECORDING_GAIN_DB_MAX - RECORDING_GAIN_DB_MIN)) * 100}%`,
					} as CSSProperties
				}
				className={styles.hudModalGainSlider}
			/>
			<span className={styles.hudModalGainValue}>{value > 0 ? `+${value}` : value} dB</span>
		</div>
	);
}

function CameraPreview({
	stream,
	error,
	unavailableLabel,
}: {
	stream: MediaStream | null;
	error: string | null;
	unavailableLabel: string;
}) {
	const videoRef = useRef<HTMLVideoElement | null>(null);

	useEffect(() => {
		const video = videoRef.current;
		if (!video) return;
		video.srcObject = stream;
		return () => {
			video.srcObject = null;
		};
	}, [stream]);

	if (error || !stream) {
		return (
			<div className={styles.cameraPreview}>
				<span className={styles.cameraPreviewFallback}>{error ? unavailableLabel : ""}</span>
			</div>
		);
	}

	// No <track>: this is a live self-view with no audio and nothing to caption.
	return <video ref={videoRef} className={styles.cameraPreview} autoPlay muted playsInline />;
}

/**
 * Device selection *and* verification in one place.
 *
 * Picking a device here never turns anything on: the HUD's mic and camera
 * buttons are plain on/off toggles that use whatever is selected here, which is
 * what separates "choose my hardware" from "start capturing it". While this
 * panel is open it holds its own preview stream and analyser so the user can
 * confirm the device actually works before recording — those are torn down with
 * the panel and are entirely separate from the recorder's capture streams.
 */
export const HudDeviceSettings = memo(function HudDeviceSettings({
	detached = false,
	showMicrophone,
	micDevices,
	cameraDevices,
	activeMicId,
	activeCameraId,
	cameraLoading,
	cameraError,
	labels,
	versionLabel,
	canCheckForUpdates,
	checkingForUpdates,
	cameraQuality,
	onSelectCameraQuality,
	micGainDb,
	systemGainDb,
	controlsLocked,
	onMicGainChange,
	onSystemGainChange,
	onSelectMic,
	onSelectCamera,
	onCheckForUpdates,
	onClose,
	panelRef,
}: {
	detached?: boolean;
	/** False where a take cannot record the microphone (see `canRecordMicrophone`). */
	showMicrophone: boolean;
	micDevices: MicrophoneDevice[];
	cameraDevices: CameraDevice[];
	activeMicId: string | undefined;
	activeCameraId: string | undefined;
	cameraLoading: boolean;
	cameraError: string | null;
	labels: HudDeviceSettingsLabels;
	/** Already interpolated ("Version 1.9.6"), or null while the main process has not
	 *  answered — the About block stays out rather than reading "Version undefined". */
	versionLabel: string | null;
	canCheckForUpdates: boolean;
	checkingForUpdates: boolean;
	cameraQuality: WebcamQualityId;
	onSelectCameraQuality: (quality: WebcamQualityId) => void;
	micGainDb: number;
	systemGainDb: number;
	/** Countdown/recording lock: a dragged thumb must not snap back to the React value. */
	controlsLocked?: boolean;
	onMicGainChange: (db: number) => void;
	onSystemGainChange: (db: number) => void;
	onSelectMic: (device: MicrophoneDevice) => void;
	onSelectCamera: (device: CameraDevice) => void;
	onCheckForUpdates: () => void;
	onClose: () => void;
	panelRef: (el: HTMLDivElement | null) => void;
}) {
	// Only reach for hardware that is actually there — otherwise opening the panel
	// on a machine with no webcam fires a getUserMedia that can only fail.
	const hasCamera = cameraDevices.length > 0 && !cameraError && !cameraLoading;
	const { level } = useAudioLevelMeter({
		enabled: showMicrophone && micDevices.length > 0,
		deviceId: activeMicId && activeMicId !== "default" ? activeMicId : undefined,
		gainDb: micGainDb,
	});
	const { stream, error: previewError } = useCameraPreviewStream({
		enabled: hasCamera,
		deviceId: activeCameraId,
	});

	const controls = (
		<>
			{showMicrophone ? (
				<>
					<div className={styles.hudMenuSectionLabel}>{labels.microphone}</div>
					{micDevices.length === 0 ? (
						<div className={styles.hudModalEmpty}>{labels.noMicrophones}</div>
					) : (
						micDevices.map((device) => {
							const isActive = device.deviceId === activeMicId;
							return (
								<button
									key={device.deviceId}
									type="button"
									role="menuitemradio"
									aria-checked={isActive}
									onClick={() => onSelectMic(device)}
									className={`${styles.languageMenuItem} ${isActive ? styles.languageMenuItemActive : ""}`}
								>
									<span className="truncate">{device.label}</span>
									{isActive ? <Check size={14} className="text-white/85" /> : null}
								</button>
							);
						})
					)}
					<div className={styles.hudModalMeterRow}>
						<span className={styles.hudModalMeterLabel}>{labels.micLevel}</span>
						<LevelMeter level={level} />
					</div>
					<div className={styles.hudModalHint}>{labels.micHint}</div>
					<GainSlider
						label={labels.micGain}
						value={micGainDb}
						onChange={onMicGainChange}
						testId="mic-gain-slider"
						disabled={controlsLocked}
					/>
				</>
			) : null}

			<div className={styles.hudMenuSectionLabel}>{labels.systemAudio}</div>
			<GainSlider
				label={labels.systemGain}
				value={systemGainDb}
				onChange={onSystemGainChange}
				testId="system-gain-slider"
				disabled={controlsLocked}
			/>

			<div className={styles.hudMenuSectionLabel}>{labels.camera}</div>
			{cameraLoading ? (
				<div className={styles.hudModalEmpty}>{labels.searching}</div>
			) : cameraError ? (
				<div className={styles.hudModalEmpty}>{labels.cameraUnavailable}</div>
			) : cameraDevices.length === 0 ? (
				<div className={styles.hudModalEmpty}>{labels.noCameras}</div>
			) : (
				cameraDevices.map((device) => {
					const isActive = device.deviceId === activeCameraId;
					return (
						<button
							key={device.deviceId}
							type="button"
							role="menuitemradio"
							aria-checked={isActive}
							onClick={() => onSelectCamera(device)}
							className={`${styles.languageMenuItem} ${isActive ? styles.languageMenuItemActive : ""}`}
						>
							<span className="truncate">{device.label}</span>
							{isActive ? <Check size={14} className="text-white/85" /> : null}
						</button>
					);
				})
			)}
			{hasCamera ? (
				<>
					{/* Below the device list, because it qualifies the camera picked
					    above. Hidden with no camera present -- a resolution control
					    over "No camera found" cannot do anything. */}
					<div className={styles.hudModalMeterRow}>
						<span className={styles.hudModalMeterLabel}>{labels.cameraQuality}</span>
					</div>
					{WEBCAM_QUALITY_IDS.map((quality) => {
						const isActive = quality === cameraQuality;
						return (
							<button
								key={quality}
								type="button"
								role="menuitemradio"
								aria-checked={isActive}
								data-testid={`camera-quality-${quality}`}
								onClick={() => onSelectCameraQuality(quality)}
								className={`${styles.languageMenuItem} ${isActive ? styles.languageMenuItemActive : ""}`}
							>
								<span className="truncate">{labels.cameraQualityOptions[quality]}</span>
								{isActive ? <Check size={11} className="text-white/85" /> : null}
							</button>
						);
					})}
					<div className={styles.hudModalMeterRow}>
						<span className={styles.hudModalMeterLabel}>{labels.preview}</span>
					</div>
					<CameraPreview
						stream={stream}
						error={previewError}
						unavailableLabel={labels.previewUnavailable}
					/>
				</>
			) : null}

			{/* The HUD has no other settings surface, and an app the user cannot ask "which
			    version am I running?" is an app whose bug reports arrive without one. The
			    update button is absent — not disabled — where a package manager owns the
			    update; see electron/install-channel.ts. */}
			{versionLabel ? (
				<>
					<div className={styles.hudMenuSectionLabel}>{labels.about}</div>
					<div className={styles.hudModalAboutRow}>
						<span className={styles.hudModalVersion}>{versionLabel}</span>
						{canCheckForUpdates ? (
							<button
								type="button"
								data-testid="hud-check-for-updates"
								onClick={onCheckForUpdates}
								disabled={checkingForUpdates}
								className={styles.hudModalAboutAction}
							>
								{checkingForUpdates ? labels.checkingForUpdates : labels.checkForUpdates}
							</button>
						) : null}
					</div>
				</>
			) : null}
		</>
	);

	return (
		<div
			ref={panelRef}
			data-hud-interactive="true"
			data-testid="hud-device-settings"
			role="dialog"
			aria-label={labels.title}
			className={`${styles.hudModal} ${styles.electronNoDrag} ${detached ? styles.hudModalDetached : `${styles.hudScrollbar} animate-mic-panel-in`}`}
		>
			<div className={styles.hudModalHeader}>
				<span className={styles.hudModalTitle}>{labels.title}</span>
				{/* Beside the X, not above it: the inline panel may have little space over its header. */}
				<Tooltip content={labels.close} side="left">
					<button
						type="button"
						aria-label={labels.close}
						onClick={onClose}
						className={styles.hudModalClose}
					>
						<X size={16} />
					</button>
				</Tooltip>
			</div>
			{detached ? (
				<div className={`${styles.hudModalBody} ${styles.hudScrollbar}`}>{controls}</div>
			) : (
				controls
			)}
		</div>
	);
});

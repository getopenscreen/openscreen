import { useCallback, useEffect, useRef, useState } from "react";
import { recordingGainScalar } from "../lib/audioMix";

export interface AudioLevelMeterOptions {
	enabled: boolean;
	deviceId?: string;
	smoothingFactor?: number;
	/** Pre-recording trim applied to the metering signal, so the bar shows what will be recorded. */
	gainDb?: number;
}

export function useAudioLevelMeter(options: AudioLevelMeterOptions) {
	const [level, setLevel] = useState(0);
	const audioContextRef = useRef<AudioContext | null>(null);
	const analyserRef = useRef<AnalyserNode | null>(null);
	// The trim belongs on the signal, before the analyser reads it. getByteFrequencyData
	// returns dB-scaled bytes, so multiplying those bytes by a linear gain would
	// saturate the bar far too early (CodeRabbit on #1631).
	const gainNodeRef = useRef<GainNode | null>(null);
	const streamRef = useRef<MediaStream | null>(null);
	const animationFrameRef = useRef<number | null>(null);
	// Keep the trim in a ref: moving the slider must rescale the bar, not tear down
	// and reopen getUserMedia on every 1 dB step.
	const gainDbRef = useRef(options.gainDb ?? 0);

	useEffect(() => {
		gainDbRef.current = options.gainDb ?? 0;
		// Live update: a slider step must not tear down getUserMedia.
		if (gainNodeRef.current) {
			gainNodeRef.current.gain.value = recordingGainScalar(gainDbRef.current);
		}
	}, [options.gainDb]);

	const cleanup = useCallback(() => {
		if (animationFrameRef.current) {
			cancelAnimationFrame(animationFrameRef.current);
			animationFrameRef.current = null;
		}
		if (streamRef.current) {
			streamRef.current.getTracks().forEach((track) => track.stop());
			streamRef.current = null;
		}
		if (gainNodeRef.current) {
			gainNodeRef.current.disconnect();
			gainNodeRef.current = null;
		}
		if (audioContextRef.current) {
			audioContextRef.current.close();
			audioContextRef.current = null;
		}
		analyserRef.current = null;
	}, []);

	useEffect(() => {
		if (!options.enabled) {
			cleanup();
			setLevel(0);
			return;
		}

		let mounted = true;

		const startMonitoring = async () => {
			try {
				const constraints: MediaStreamConstraints = {
					audio: options.deviceId ? { deviceId: { exact: options.deviceId } } : true,
					video: false,
				};

				const stream = await navigator.mediaDevices.getUserMedia(constraints);

				if (!mounted) {
					stream.getTracks().forEach((track) => track.stop());
					return;
				}

				streamRef.current = stream;

				const audioContext = new AudioContext();
				if (audioContext.state === "suspended") {
					await audioContext.resume();
				}
				audioContextRef.current = audioContext;

				const analyser = audioContext.createAnalyser();
				analyser.fftSize = 256;
				analyser.smoothingTimeConstant = options.smoothingFactor ?? 0.8;
				analyserRef.current = analyser;

				const source = audioContext.createMediaStreamSource(stream);
				const gainNode = audioContext.createGain();
				gainNode.gain.value = recordingGainScalar(gainDbRef.current);
				source.connect(gainNode);
				gainNode.connect(analyser);
				gainNodeRef.current = gainNode;

				const dataArray = new Uint8Array(analyser.frequencyBinCount);

				const updateLevel = () => {
					if (!mounted || !analyserRef.current) return;

					analyser.getByteFrequencyData(dataArray);

					let sum = 0;
					for (let i = 0; i < dataArray.length; i++) {
						sum += dataArray[i] * dataArray[i];
					}
					const rms = Math.sqrt(sum / dataArray.length);
					// The trim is already in the signal via gainNode; these bytes are the
					// analyser's post-gain reading, so no second multiplication here.
					const normalizedLevel = Math.min(100, (rms / 255) * 100 * 2);

					setLevel(normalizedLevel);
					animationFrameRef.current = requestAnimationFrame(updateLevel);
				};

				updateLevel();
			} catch (err) {
				console.error("Error starting audio level monitoring:", err);
				if (mounted) {
					setLevel(0);
				}
			}
		};

		startMonitoring();

		return () => {
			mounted = false;
			cleanup();
		};
	}, [options.enabled, options.deviceId, options.smoothingFactor, cleanup]);

	return { level };
}

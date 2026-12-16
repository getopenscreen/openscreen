import { Monitor, Pause, Play, Square } from "lucide-react";
import { useEffect, useState } from "react";
import { useScopedT } from "@/contexts/I18nContext";
import type { HotkeyNotificationPayload, RecordingHotkeyNoticeState } from "@/lib/shortcuts";

function NoticeIcon({ state }: { state: RecordingHotkeyNoticeState }) {
	switch (state) {
		case "started":
			return (
				<span
					aria-hidden
					className="inline-block h-2.5 w-2.5 shrink-0 rounded-full bg-[#ef4444] shadow-[0_0_8px_rgba(239,68,68,0.8)]"
				/>
			);
		case "paused":
			return <Pause size={14} className="shrink-0 text-amber-400" aria-hidden />;
		case "resumed":
			return <Play size={14} className="shrink-0 text-[#10b981] fill-[#10b981]" aria-hidden />;
		case "stopped":
			return <Square size={12} className="shrink-0 text-white/80 fill-white/80" aria-hidden />;
		case "selectSource":
			return <Monitor size={14} className="shrink-0 text-[#60a5fa]" aria-hidden />;
	}
}

/**
 * Brief, click-through on-screen pill shown whenever a global hotkey triggers a
 * recording state change (start / pause / resume / stop).
 */
export function HotkeyNotificationOverlay() {
	const t = useScopedT("shortcuts");
	const [payload, setPayload] = useState<HotkeyNotificationPayload | null>(null);
	const [visible, setVisible] = useState(false);

	useEffect(() => {
		return window.electronAPI?.onHotkeyNotification?.((next) => {
			if (next) {
				setPayload(next);
				setVisible(true);
			} else {
				setVisible(false);
			}
		});
	}, []);

	if (!payload) {
		return null;
	}

	const label = (() => {
		switch (payload.state) {
			case "started":
				return t("notifications.started");
			case "paused":
				return t("notifications.paused");
			case "resumed":
				return t("notifications.resumed");
			case "stopped":
				return t("notifications.stopped");
			case "selectSource":
				return t("notifications.selectSource");
		}
	})();

	return (
		<div className="w-screen h-screen bg-transparent flex items-center justify-center pointer-events-none select-none px-3">
			<div
				key={payload.id ?? payload.state}
				role="status"
				aria-live="polite"
				data-testid="hotkey-notification-pill"
				data-state={payload.state}
				data-visible={visible ? "true" : "false"}
				className={[
					"flex items-center gap-2.5 rounded-full border border-white/15 bg-[#14171c]/95 px-4 py-2 text-white shadow-[0_12px_32px_rgba(0,0,0,0.55)] backdrop-blur-md transition-all duration-200",
					visible ? "opacity-100 translate-y-0 scale-100" : "opacity-0 -translate-y-1.5 scale-95",
				].join(" ")}
			>
				<NoticeIcon state={payload.state} />
				<span className="text-[13px] font-medium leading-none tracking-[-0.01em] text-white/95 whitespace-nowrap">
					{label}
				</span>
				{payload.shortcut ? (
					<kbd className="ml-0.5 rounded-md border border-white/15 bg-white/10 px-1.5 py-0.5 font-mono text-[11px] leading-none text-white/75 whitespace-nowrap">
						{payload.shortcut}
					</kbd>
				) : null}
			</div>
		</div>
	);
}

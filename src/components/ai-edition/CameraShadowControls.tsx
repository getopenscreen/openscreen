import { useScopedT } from "@/contexts/I18nContext";
import type {
	EditorSettingsPatch,
	EditorSettingsSnapshot,
} from "@/lib/ai-edition/store/editorSettings";
import {
	matchingWebcamShadowPreset,
	WEBCAM_SHADOW_PRESETS,
	type WebcamShadowPresetId,
	type WebcamShadowValues,
	webcamShadowCss,
	webcamShadowPresetPatch,
} from "@/lib/webcamShadowStyles";
import css from "./CameraShadowControls.module.css";
import styles from "./NewEditorShell.module.css";
import { ChoiceRow } from "./RightPanes";

/** Preview scale: what a 1080 px shadow becomes in a tile. */
const TILE_SCALE = 0.11;

type ShadowSettings = Pick<
	EditorSettingsSnapshot,
	| "webcamShadowPreset"
	| "webcamShadowOffsetX"
	| "webcamShadowOffsetY"
	| "webcamShadowBlur"
	| "webcamShadowSpread"
	| "webcamShadowOpacity"
	| "webcamShadowColor"
>;

function valuesOf(settings: ShadowSettings): WebcamShadowValues {
	return {
		offsetX: settings.webcamShadowOffsetX,
		offsetY: settings.webcamShadowOffsetY,
		blur: settings.webcamShadowBlur,
		spread: settings.webcamShadowSpread,
		opacity: settings.webcamShadowOpacity,
		color: settings.webcamShadowColor,
	};
}

/**
 * The picture-in-picture camera's shadow: six presets, each tile drawing its own shadow. A
 * preset is one `set` that writes its values and its id. A shadow from before the presets that
 * matches none of them presses none.
 */
export function CameraShadowControls({
	settings,
	disabled,
	set,
}: {
	settings: ShadowSettings;
	disabled: boolean;
	set: (patch: EditorSettingsPatch) => unknown;
}) {
	const ts = useScopedT("settings");
	const pressed = matchingWebcamShadowPreset(valuesOf(settings), settings.webcamShadowPreset);

	return (
		<div className={css.root}>
			<div className={styles.sectionLabel}>{ts("effects.shadow")}</div>
			<div style={{ padding: "0 var(--sp-4) 12px" }}>
				<ChoiceRow<WebcamShadowPresetId | "">
					label={ts("effects.shadow")}
					display="both"
					tiles
					columns={3}
					options={WEBCAM_SHADOW_PRESETS.map((p) => ({
						value: p.id,
						label: ts(`layout.cameraShadow.${p.id}`),
						title: ts(`layout.cameraShadow.${p.id}Tip`),
						icon: <ShadowTile values={p} />,
					}))}
					value={pressed ?? ""}
					disabled={disabled}
					onChange={(id) => {
						if (id !== "") void set(webcamShadowPresetPatch(id));
					}}
				/>
			</div>
		</div>
	);
}

/** A preset's picture: a camera on a small stage, casting that preset's shadow. */
function ShadowTile({ values }: { values: WebcamShadowValues }) {
	return (
		<span className={css.tileStage} aria-hidden="true">
			<span className={css.tileCamera} style={{ boxShadow: webcamShadowCss(values, TILE_SCALE) }} />
		</span>
	);
}

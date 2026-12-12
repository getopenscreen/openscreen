export const HANDOFF_ACTIONS = [
	"trim",
	"zoom",
	"layout",
	"annotate",
	"captions",
	"chapterBar",
	"look",
	"translate",
	"audio",
	"export",
] as const;

export type HandoffAction = (typeof HANDOFF_ACTIONS)[number];

export const HANDOFF_ACTION_GROUPS = [
	{
		id: "edit",
		actions: ["trim", "zoom", "layout", "annotate"],
	},
	{
		id: "visual",
		actions: ["captions", "chapterBar", "look", "translate"],
	},
	{
		id: "delivery",
		actions: ["audio", "export"],
	},
] as const satisfies ReadonlyArray<{ id: string; actions: readonly HandoffAction[] }>;

export type HandoffActionGroupId = (typeof HANDOFF_ACTION_GROUPS)[number]["id"];

const english = {
	title: "AI Editing",
	tooltip: "Prepare an OpenScreen MCP editing task",
	openProject: "Open a project to prepare an editing task.",
	pathLoading: "Loading project file path…",
	pathUnavailable: "Project file path unavailable",
	togglePathTip: "Click to expand or collapse the full .openscreen file path",
	goal: "Editing goal",
	goalPlaceholder:
		"For example, cut repeated takes and idle waits, keep key actions and results, and preserve exact spelling of OpenScreen and MCP.",
	actions: "Actions",
	actionsHint: "OpenScreen MCP capabilities",
	groupLabels: {
		edit: "Edit & Camera",
		visual: "Captions, Chapters & Look",
		delivery: "Audio & Delivery",
	} satisfies Record<HandoffActionGroupId, string>,
	actionLabels: {
		trim: "Rough cut & pacing",
		zoom: "Smart zooms",
		layout: "Camera layout switches",
		annotate: "Privacy blur & callouts",
		captions: "Transcript & captions",
		chapterBar: "Bottom chapter bar",
		look: "Aspect & visual look",
		translate: "Translate subtitles",
		audio: "Audio loudness & mix",
		export: "Export video & notes",
	} satisfies Record<HandoffAction, string>,
	actionTips: {
		trim: "Cut silences, fillers and repeated takes; speed up slow waits.",
		zoom: "Add click-based or cursor-guided zooms around key UI actions.",
		layout: "Switch between PiP, split screen, screen-only and full camera.",
		annotate: "Inspect frames to blur private details and add callouts or arrows.",
		captions: "Transcribe, proofread terms against vocabulary, and style captions.",
		chapterBar: "Segment by content and overlay a bottom chapter progress bar via shader effect.",
		look: "Adjust aspect ratio (e.g. 16:9 or 9:16), background, frame, or style preset.",
		translate: "Create a translated caption layer and optionally export SRT.",
		audio: "Check loudness and silences, balance gain, or mix voiceover/music.",
		export: "Export MP4/audio or a Markdown chapter list to the requested destination.",
	} satisfies Record<HandoffAction, string>,
	layoutUnavailableTip: "No webcam track in this project",
	badges: {
		clips: (count: number) => `${count} ${count === 1 ? "clip" : "clips"}`,
		assets: (count: number) => `${count} ${count === 1 ? "asset" : "assets"}`,
		transcribed: "Transcribed",
		partialTranscript: "Partial transcript",
		needsTranscript: "Needs transcript",
		cursorTrack: "Cursor track",
		webcam: "Webcam",
		vocabulary: "Vocabulary set",
	},
	outputDirectory: "Delivery folder",
	optionalDelivery: "Delivery folder (optional)",
	chooseDirectory: "Choose folder",
	clearDirectory: "Clear folder",
	chooseFailed: "Could not open the folder picker.",
	preview: "Preview task",
	copy: "Copy task",
	previewDescription:
		"Review and paste into any AI assistant connected to OpenScreen MCP (Codex, Antigravity, Claude Code).",
	handoffHint:
		"Paste into an AI assistant connected to OpenScreen MCP to edit live by project ID with undo support.",
	copied: "Task copied. Paste it into your MCP-connected AI assistant.",
	copyFailed: "Could not copy. You can copy the task manually from the preview.",
	missingGoal: "Enter an editing goal or select at least one action.",
	task: {
		intro: "Use OpenScreen MCP to edit this project:",
		projectTitle: "Project name",
		projectId: "projectId",
		projectFile:
			"Project file (read-only locator for metadata or resolving original media paths; perform all edits through OpenScreen MCP and never overwrite this file directly)",
		timelineOverview: "Timeline overview",
		noClips: "No clips on the timeline yet",
		vocabulary: "Project vocabulary (preferred spelling for transcription and proofreading)",
		goalHeading: "## Core Goal (highest priority — overrides any default below if they conflict)",
		actionsHeading: "## Requested Actions",
		deliveryHeading: "## Delivery",
		rulesHeading: "## Execution & Verification",
		actionsText: {
			trim: "Rough cut & pacing: use the transcript to cut repeated takes, flubs, fillers and dead waits with non-destructive trims (removeWords / addTrims); optionally speed up slow stretches (addSpeed) while keeping key actions and results clear.",
			zoom: "Smart zooms: combine recorded clicks and pointer telemetry (addAutoZooms / getCursorTrack / addZooms) to zoom in where details matter, without hiding outcomes or creating jarring jump cuts.",
			layout:
				"Camera layout switches: switch naturally between picture-in-picture, split-screen, screen-only and camera-only layouts (addLayoutChange) to match the narrative without covering important UI.",
			annotate:
				"Privacy blur & callouts: inspect frames first (getContactSheet / getFrames), blur sensitive info such as emails, tokens or passwords, and add text callouts or arrows where helpful (addAnnotation).",
			captions:
				"Transcript & captions: reuse or run local transcription (transcribe); update project vocabulary (setVocabulary) with any domain terms from the goal, proofread misheard words against the vocabulary/context with setWordText (fixing text only without cutting audio), and verify caption styling and post-cut timing (setCaptionSettings).",
			chapterBar:
				"Bottom chapter bar: segment the edited programme into chapters using post-cut playback timestamps, render a matching-width transparent PNG containing crisp chapter titles and vertical dividers, and apply it across the video with addEffect (WGSL shader + image(), using ctx.time to highlight playback progress and the active chapter, target 'image'). If captions are enabled, raise caption insetY so they do not overlap the bar, and verify layout and highlights with getFrames.",
			look: "Aspect & visual look: adjust aspect ratio (e.g. 16:9 or 9:16), background, device frame, cursor look or apply a style preset (listStylePresets / applyStylePreset / setEditorSettings) to match the goal.",
			translate:
				"Translate subtitles: translate corrected captions into the language requested in the goal (if unspecified, confirm the target language with the user or default to English), store the layer with putCaptionTranslation, and export SRT via exportCaptions when requested.",
			audio:
				"Audio loudness & mix: run getAudioReport to check loudness, peaks and long silences, then tune gain or balance voiceover/music tracks and fades as needed.",
			export:
				"Export video & notes: export the requested video/audio deliverables (exportVideo / exportAudio) and/or a Markdown chapter list using post-cut playback timestamps, following any format, resolution or fps specified in the goal.",
		} satisfies Record<HandoffAction, string>,
		outputInstructions:
			"Write each requested deliverable to an absolute file path inside this folder using descriptive filenames without overwriting existing files.",
		noOutputDirectory:
			"No delivery folder was specified. Confirm the save location and any unspecified export settings with the user before writing files to disk.",
		ruleInspectAndCheckpoint:
			"- Call getCurrentDocument first to inspect the live project, assets and timeline; call createCheckpoint before making any edits.",
		ruleVisualCheck:
			"- After editing, call getContactSheet or getBeforeAfter to inspect key frames and verify framing, zooms, captions and overlays.",
		ruleVisualAndAudioCheck:
			"- After editing, call getContactSheet or getBeforeAfter to inspect key frames, and check getAudioReport to verify loudness and silences.",
		ruleReport:
			"- Report the main changes, self-check findings, actual output paths, and anything that could not be completed.",
	},
};

const simplifiedChinese: typeof english = {
	title: "AI 剪辑",
	tooltip: "准备 OpenScreen MCP 剪辑任务",
	openProject: "请先打开一个工程，再准备剪辑任务。",
	pathLoading: "正在读取工程文件路径…",
	pathUnavailable: "暂时无法读取工程文件路径",
	togglePathTip: "点击展开或收起完整 .openscreen 工程路径",
	goal: "你想怎么剪？",
	goalPlaceholder:
		"例如：剪掉重说、口误和无效等待，保留关键操作及结果。专有名词 OpenScreen、MCP 保留原拼写。",
	actions: "本次要做",
	actionsHint: "按 OpenScreen MCP 能力组合",
	groupLabels: {
		edit: "剪辑与镜头",
		visual: "字幕、章节与外观",
		delivery: "音频与交付",
	},
	actionLabels: {
		trim: "口播粗剪与节奏",
		zoom: "智能缩放特写",
		layout: "摄像头布局切换",
		annotate: "隐私打码与标注",
		captions: "转录与字幕校对",
		chapterBar: "底部章节进度条",
		look: "画幅与外观包装",
		translate: "多语字幕翻译",
		audio: "音频响度与混音",
		export: "导出成片与清单",
	},
	actionTips: {
		trim: "剪掉静音、口误与重说，慢操作可配合加速。",
		zoom: "结合点击与光标轨迹在关键操作处添加缩放。",
		layout: "按讲解节奏在画中画、分屏、仅屏幕与全屏摄像头间切换。",
		annotate: "先抽帧识别邮箱/Token 等敏感信息打码，或加文字与箭头标注。",
		captions: "生成或复用转录，结合专词库校对错别字并调整画面字幕样式。",
		chapterBar: "按成片内容分章，用着色器叠加底部章节进度条并高亮当前进度。",
		look: "调整画幅比例（如 16:9 / 9:16）、背景、边框或套用风格预设。",
		translate: "按目标语言建立字幕翻译层，按需导出 SRT。",
		audio: "检查响度与静音段，调整音量增益或配音/BGM 混音。",
		export: "按目标规格导出 MP4、音频或 Markdown 章节清单。",
	},
	layoutUnavailableTip: "当前工程素材无摄像头轨道",
	badges: {
		clips: (count: number) => `${count} 段入轨`,
		assets: (count: number) => `${count} 段素材`,
		transcribed: "已有转录",
		partialTranscript: "部分转录",
		needsTranscript: "待转录",
		cursorTrack: "含光标轨迹",
		webcam: "含摄像头",
		vocabulary: "已配术语库",
	},
	outputDirectory: "交付目录",
	optionalDelivery: "交付目录（可选）",
	chooseDirectory: "选择目录",
	clearDirectory: "清除目录",
	chooseFailed: "无法打开目录选择窗口。",
	preview: "预览任务",
	copy: "复制任务",
	previewDescription:
		"核对后复制，粘贴到已连接 OpenScreen MCP 的 AI 助手（Codex / Antigravity / Claude Code）即可执行。",
	handoffHint: "复制后粘贴到已连接 OpenScreen MCP 的 AI 助手，通过工程 ID 实时编辑并支持撤销。",
	copied: "任务已复制，粘贴到已连接 OpenScreen MCP 的 AI 助手即可。",
	copyFailed: "复制失败，可以从预览中手动复制任务。",
	missingGoal: "请填写剪辑目标或至少勾选一项处理动作。",
	task: {
		intro: "请通过 OpenScreen MCP 处理以下工程：",
		projectTitle: "工程名称",
		projectId: "projectId",
		projectFile:
			"工程文件（仅作只读定位或索引原始素材路径用，编辑一律通过 OpenScreen MCP 执行，切勿直接改写该文件）",
		timelineOverview: "当前时间线概览",
		noClips: "当前时间线尚无片段",
		vocabulary: "工程术语词库（转录与字幕校对优先沿用以下拼写）",
		goalHeading: "## 核心目标（优先级最高，如与下方默认动作冲突以本节为准）",
		actionsHeading: "## 本次执行的业务动作",
		deliveryHeading: "## 交付目录",
		rulesHeading: "## 执行与验收规范",
		actionsText: {
			trim: "口播粗剪与节奏：基于转录定位重说、口误、语气词与无效等待，用非破坏性裁剪（removeWords / addTrims）收紧节奏；对较长等待过程可配合变速（addSpeed）加速，保留关键操作及结果画面。",
			zoom: "智能缩放特写：结合录屏点击与光标轨迹（addAutoZooms / getCursorTrack / addZooms），在需要看清界面细节的操作处添加缩放，避免遮挡操作结果或出现硬切跳变。",
			layout:
				"摄像头布局切换：结合画面内容与讲解节奏，在画中画、分屏、仅屏幕或全屏摄像头之间做自然切换（addLayoutChange），避免摄像头遮挡核心演示区域。",
			annotate:
				"隐私打码与标注：先抽帧检查画面（getContactSheet / getFrames），对邮箱、Token、密码或隐私窗口添加模糊/马赛克遮罩，并在重点步骤补充文字提示或指示箭头（addAnnotation）。",
			captions:
				"转录与字幕校对：复用或运行本地转录（transcribe）；如核心目标包含专有名词先更新工程词库（setVocabulary），随后对照词库与上下文逐段校对听错或读音偏差的词（用 setWordText 只修正字幕文字、不剪原音频），并确认画面字幕样式与剪后播放时间对齐（setCaptionSettings）。",
			chapterBar:
				"底部章节进度条：根据剪后成片内容与实际播放时间划分章节，生成与成片同宽的透明底章节标题与分隔线 PNG，再通过 addEffect（WGSL shader + image()，用 ctx.time 按比例高亮播放进度与当前章节，target 设为 image）叠加到全片底部；如同时开启画面字幕，适当提高字幕 insetY 避免与章节条重叠，并用 getFrames 抽帧核对排版与高亮位置。",
			look: "画幅与外观包装：按核心目标调整画幅比例（如 16:9 横屏 / 9:16 竖屏）、背景壁纸、设备边框或套用风格预设（listStylePresets / applyStylePreset / setEditorSettings）。",
			translate:
				"多语字幕翻译：按核心目标指定的语言（若未指定请先向我确认目标语言，或默认英文），用 getCaptionTranslationUnits 与 putCaptionTranslation 建立翻译层，按需通过 exportCaptions 导出对应语言 SRT。",
			audio:
				"音频响度与混音：调用 getAudioReport 检查整体响度、峰值与异常静音段，按需调整音量增益或配音/BGM 平衡与淡入淡出。",
			export:
				"导出成片与清单：按核心目标要求的画幅、清晰度与产物类型导出视频/音频（exportVideo / exportAudio）或交付基于成片播放时间的 Markdown 章节清单。",
		},
		outputInstructions:
			"将所选产物写到该目录下的绝对文件路径。使用能识别内容的文件名，避免覆盖现有文件。",
		noOutputDirectory: "未指定交付目录。请在向本机写入文件前，先向我确认保存路径与具体导出规格。",
		ruleInspectAndCheckpoint:
			"- 先调用 getCurrentDocument 核对当前工程、素材与时间线状态；开始任何修改前先创建检查点（createCheckpoint）。",
		ruleVisualCheck:
			"- 修改完成后，调用 getContactSheet 或 getBeforeAfter 抽检关键帧，确认画面、缩放、字幕与遮罩无明显异常。",
		ruleVisualAndAudioCheck:
			"- 修改完成后，调用 getContactSheet 或 getBeforeAfter 抽检关键帧，并结合 getAudioReport 核对响度与静音段。",
		ruleReport: "- 完成后简述主要改动、自检结果、实际产物路径及未能完成的事项。",
	},
};

export function getHandoffCopy(locale: string) {
	return locale === "zh-CN" ? simplifiedChinese : english;
}

export type HandoffCopy = ReturnType<typeof getHandoffCopy>;

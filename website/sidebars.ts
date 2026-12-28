import type { SidebarsConfig } from "@docusaurus/plugin-content-docs";

const sidebars: SidebarsConfig = {
	mainSidebar: [
		{
			type: "category",
			label: "Getting Started",
			collapsible: false,
			items: ["intro", "installation", "quick-start", "faq"],
		},
		{
			type: "category",
			label: "Features",
			collapsible: false,
			items: [
				"recording",
				"media-library",
				"editing-timeline",
				"captions",
				"voice-and-avatar",
				"ai-editing",
				"effects",
				"export",
				"cli",
			],
		},
		{
			type: "category",
			label: "Guides",
			collapsible: false,
			items: ["guides/product-demo-video", "guides/agent-demo"],
		},
		{
			type: "category",
			label: "Community",
			collapsible: false,
			items: [
				{
					type: "link",
					label: "Contributing",
					href: "https://github.com/getopenscreen/openscreen/blob/main/CONTRIBUTING.md",
				},
				{
					type: "link",
					label: "Roadmap",
					href: `https://github.com/getopenscreen/openscreen/blob/${process.env.OPENSCREEN_ROADMAP_REF || "main"}/ROADMAP.md`,
				},
			],
		},
	],
};

export default sidebars;

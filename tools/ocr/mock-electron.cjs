// Stand-in for the electron module when the OCR comparison runner executes in
// plain Node (see tools/ocr/compare-engines.ts). Only the pieces the engines
// touch are implemented.
module.exports = {
	app: {
		isPackaged: false,
		getPath: (name) => {
			const os = require("node:os");
			const path = require("node:path");
			if (name === "tmp") return os.tmpdir();
			return path.join(os.tmpdir(), "openscreen-ocr-compare", name || "userData");
		},
	},
	nativeImage: {},
};

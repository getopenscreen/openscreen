// koffi smoke v3: Buffer-backed out params
const path = require("node:path");
const koffi = require("koffi");
const { PNG } = require("pngjs");

const rt = process.argv[2];
const imgPath = process.argv[3];

const kernel32 = koffi.load("kernel32.dll");
kernel32.func("SetDllDirectoryW", "bool", ["str16"])(rt);
const oneocr = koffi.load(path.join(rt, "oneocr.dll"));

// Registers the struct by name; the signature at the RunOcrPipeline call below
// references it as "Img *".
void koffi.struct("Img", {
	t: "int",
	col: "int",
	row: "int",
	unk: "int",
	step: "int64",
	data: "void *",
});

const CreateOcrInitOptions = oneocr.func("CreateOcrInitOptions", "int64", ["int64 *"]);
const OcrInitOptionsSetUseModelDelayLoad = oneocr.func(
	"OcrInitOptionsSetUseModelDelayLoad",
	"int64",
	["int64", "int8"],
);
const CreateOcrPipeline = oneocr.func("CreateOcrPipeline", "int64", [
	"str",
	"str",
	"int64",
	"int64 *",
]);
const CreateOcrProcessOptions = oneocr.func("CreateOcrProcessOptions", "int64", ["int64 *"]);
const OcrProcessOptionsSetMaxRecognitionLineCount = oneocr.func(
	"OcrProcessOptionsSetMaxRecognitionLineCount",
	"int64",
	["int64", "int64"],
);
const RunOcrPipeline = oneocr.func("RunOcrPipeline", "int64", [
	"int64",
	"Img *",
	"int64",
	"int64 *",
]);
const GetOcrLineCount = oneocr.func("GetOcrLineCount", "int64", ["int64", "int64 *"]);
const GetOcrLine = oneocr.func("GetOcrLine", "int64", ["int64", "int64", "int64 *"]);
const GetOcrLineContent = oneocr.func("GetOcrLineContent", "int64", ["int64", "void *"]);
const GetOcrLineBoundingBox = oneocr.func("GetOcrLineBoundingBox", "int64", ["int64", "float *"]);

const ctxBuf = Buffer.alloc(8);
if (CreateOcrInitOptions(ctxBuf) !== 0) throw new Error("CreateOcrInitOptions");
const ctx = ctxBuf.readBigInt64LE(0);
console.log("ctx:", ctx);
if (OcrInitOptionsSetUseModelDelayLoad(ctx, 0) !== 0) throw new Error("SetUseModelDelayLoad");

const KEY = 'kj)TGtrK>f]b[Piow.gU+nC@s""""""4';
const pipelineBuf = Buffer.alloc(8);
if (CreateOcrPipeline(path.join(rt, "oneocr.onemodel"), KEY, ctx, pipelineBuf) !== 0)
	throw new Error("CreateOcrPipeline");
const pipeline = pipelineBuf.readBigInt64LE(0);
console.log("pipeline:", pipeline);

const optionsBuf = Buffer.alloc(8);
if (CreateOcrProcessOptions(optionsBuf) !== 0) throw new Error("CreateOcrProcessOptions");
const options = optionsBuf.readBigInt64LE(0);
if (OcrProcessOptionsSetMaxRecognitionLineCount(options, 1000n) !== 0)
	throw new Error("SetMaxLineCount");

const png = PNG.sync.read(require("node:fs").readFileSync(imgPath));
const bgra = Buffer.alloc(png.width * png.height * 4);
for (let i = 0; i < png.width * png.height; i++) {
	bgra[i * 4] = png.data[i * 4 + 2];
	bgra[i * 4 + 1] = png.data[i * 4 + 1];
	bgra[i * 4 + 2] = png.data[i * 4];
	bgra[i * 4 + 3] = png.data[i * 4 + 3];
}
const img = {
	t: 3,
	col: png.width,
	row: png.height,
	unk: 0,
	step: BigInt(4 * png.width),
	data: bgra,
};

const instanceBuf = Buffer.alloc(8);
if (RunOcrPipeline(pipeline, img, options, instanceBuf) !== 0) throw new Error("RunOcrPipeline");
const instance = instanceBuf.readBigInt64LE(0);

const countBuf = Buffer.alloc(8);
if (GetOcrLineCount(instance, countBuf) !== 0) throw new Error("GetOcrLineCount");
const count = countBuf.readBigInt64LE(0);
console.log("lines:", count.toString());

for (let i = 0n; i < count; i++) {
	process.stdout.write(`[line ${i}] `);
	const lineBuf = Buffer.alloc(8);
	if (GetOcrLine(instance, i, lineBuf) !== 0) throw new Error("GetOcrLine " + i);
	process.stdout.write("lineHandle ok, ");
	const line = lineBuf.readBigInt64LE(0);
	const contentPtrBuf = Buffer.alloc(8);
	process.stdout.write("content... ");
	if (GetOcrLineContent(line, contentPtrBuf) !== 0) throw new Error("GetOcrLineContent");
	const charPtr = contentPtrBuf.readBigUInt64LE(0);
	process.stdout.write(`charPtr=${charPtr} decode... `);
	const ucrt = koffi.load("ucrtbase.dll");
	const strlen = ucrt.func("strlen", "uint64", ["void *"]);
	const memcpy = ucrt.func("memcpy", "void *", ["void *", "void *", "uint64"]);
	const len = charPtr === 0n ? 0 : Number(strlen(charPtr));
	let text = "";
	if (len > 0) {
		const out = Buffer.alloc(len);
		memcpy(out, charPtr, BigInt(len));
		text = out.toString("utf-8");
	}
	process.stdout.write("decoded. ");
	const bbPtrBuf = Buffer.alloc(8);
	if (GetOcrLineBoundingBox(line, bbPtrBuf) !== 0) throw new Error("GetOcrLineBoundingBox");
	const boxPtr = bbPtrBuf.readBigUInt64LE(0);
	const bbRaw = Buffer.alloc(32);
	memcpy(bbRaw, boxPtr, 32);
	const f = new Float32Array(bbRaw.buffer);
	const xs = [f[0], f[2], f[4], f[6]];
	const ys = [f[1], f[3], f[5], f[7]];
	console.log(
		`  | ${text}  box=(${Math.min(...xs)},${Math.min(...ys)})-(${Math.max(...xs)},${Math.max(...ys)})`,
	);
}
console.log("SMOKE OK");

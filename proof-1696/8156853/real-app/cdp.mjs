// Tiny CDP client: node cdp.mjs list | eval <urlPart> <js> | shot <urlPart> <out.png>
import { writeFileSync } from "node:fs";
const port = process.env.CDP_PORT || 9222;
const [cmd, part, arg, arg2] = process.argv.slice(2);
const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
if (cmd === "list") {
	for (const t of targets) console.log(t.type, t.url, t.title);
	process.exit(0);
}
const t = targets.find((x) => (x.type === "page" && x.url.includes(part)) || x.type === part);
if (!t) throw new Error(`no page matching ${part}`);
const ws = new WebSocket(t.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener("open", r));
let id = 0;
const send = (method, params = {}) =>
	new Promise((resolve) => {
		const my = ++id;
		const on = (e) => {
			const m = JSON.parse(e.data);
			if (m.id === my) {
				ws.removeEventListener("message", on);
				resolve(m);
			}
		};
		ws.addEventListener("message", on);
		ws.send(JSON.stringify({ id: my, method, params }));
	});
if (cmd === "eval") {
	const r = await send("Runtime.evaluate", { expression: arg, awaitPromise: true, returnByValue: true, userGesture: true });
	console.log(JSON.stringify(r.result?.result?.value ?? r.result ?? r.error));
} else if (cmd === "click") {
	const [x, y] = [Number(arg), Number(arg2)];
	for (const type of ["mousePressed", "mouseReleased"]) await send("Input.dispatchMouseEvent", { type, x, y, button: "left", clickCount: 1 });
	console.log("clicked", x, y);
} else if (cmd === "canvas") {
	const q = await send("Runtime.evaluate", { expression: "(()=>{const c=[...document.querySelectorAll('canvas')].sort((a,b)=>b.width*b.height-a.width*a.height)[0];const r=c.getBoundingClientRect();return [r.x,r.y,r.width,r.height]})()", returnByValue: true });
	const [x, y, width, height] = q.result.result.value;
	const r = await send("Page.captureScreenshot", { format: "png", clip: { x, y, width, height, scale: 1 } });
	writeFileSync(arg, Buffer.from(r.result.data, "base64"));
	console.log("saved", arg, Math.round(width), Math.round(height));
} else if (cmd === "shot") {
	const r = await send("Page.captureScreenshot", { format: "png" });
	writeFileSync(arg, Buffer.from(r.result.data, "base64"));
	console.log("saved", arg);
}
ws.close();
process.exit(0);

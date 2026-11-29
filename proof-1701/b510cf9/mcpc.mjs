// Minimal MCP stdio client: node mcpc.mjs <calls.json> <cmd> [args...]
// calls.json: [{"tool":"name","args":{}} | {"sleep":ms}]
import { spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
const vars = {};

const [callsFile, cmd, ...cmdArgs] = process.argv.slice(2);
const calls = JSON.parse(readFileSync(callsFile, "utf8"));
const child = spawn(cmd, cmdArgs, { stdio: ["pipe", "pipe", "pipe"] });
child.on("exit", (c, s) => console.error("[child exit]", c, s));
child.stderr.on("data", (d) => process.stderr.write("[err] " + d));
let buf = "";
const waiters = new Map();
child.stdout.on("data", (d) => {
	buf += d;
	let i;
	while ((i = buf.indexOf("\n")) >= 0) {
		const line = buf.slice(0, i).trim();
		buf = buf.slice(i + 1);
		if (!line) continue;
		let msg;
		try { msg = JSON.parse(line); } catch { console.error("[non-json]", line); continue; }
		if (msg.id !== undefined && waiters.has(msg.id)) { waiters.get(msg.id)(msg); waiters.delete(msg.id); }
	}
});
let nextId = 1;
const rpc = (method, params) => new Promise((res) => {
	const id = nextId++;
	waiters.set(id, res);
	child.stdin.write(JSON.stringify({ jsonrpc: "2.0", id, method, params }) + "\n");
});
const show = (o) => {
	const s = JSON.stringify(o, (k, v) => (k === "data" && typeof v === "string" && v.length > 200 ? `<${v.length} b64 chars>` : v));
	console.log(s.length > 4000 ? s.slice(0, 4000) + "…" : s);
};

const init = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "e2e", version: "1" } });
show({ init: init.result?.serverInfo ?? init });
child.stdin.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
for (const c of calls) {
	if (c.sleep) { await new Promise((r) => setTimeout(r, c.sleep)); continue; }
	console.log(`>>> ${c.tool} ${JSON.stringify(c.args ?? {})}`);
	const args = JSON.parse(JSON.stringify(c.args ?? {}).replaceAll("{{projectId}}", vars.projectId ?? ""));
	const r = await rpc("tools/call", { name: c.tool, arguments: args });
	show(r.result ?? r);
	const m = JSON.stringify(r).match(/projectId\\*":\\*"([^"\\]+)/);
	if (m && !vars.projectId) vars.projectId = m[1];
	for (const [i, x] of (r.result?.content ?? []).entries()) if (x.type === "image") writeFileSync(`${c.tool}-${i}.${x.mimeType.split("/")[1]}`, Buffer.from(x.data, "base64"));
}
child.stdin.end();
child.kill();
process.exit(0);

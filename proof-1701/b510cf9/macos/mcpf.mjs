// MCP client over two fifos: node mcpf.mjs <calls.json> <inFifo> <outFifo>
import { createReadStream, createWriteStream, readFileSync, writeFileSync } from "node:fs";
const [callsFile, inF, outF] = process.argv.slice(2);
const calls = JSON.parse(readFileSync(callsFile, "utf8"));
const w = createWriteStream(inF), r = createReadStream(outF);
let buf = ""; const waiters = new Map(); const vars = {};
r.on("data", (d) => { buf += d; let i; while ((i = buf.indexOf("\n")) >= 0) { const line = buf.slice(0, i).trim(); buf = buf.slice(i + 1); if (!line) continue; let m; try { m = JSON.parse(line); } catch { console.error("[non-json]", line); continue; } if (m.id !== undefined && waiters.has(m.id)) { waiters.get(m.id)(m); waiters.delete(m.id); } } });
let id = 1;
const rpc = (method, params) => new Promise((res) => { const i = id++; waiters.set(i, res); w.write(JSON.stringify({ jsonrpc: "2.0", id: i, method, params }) + "\n"); });
const show = (o) => { const s = JSON.stringify(o, (k, v) => (k === "data" && typeof v === "string" && v.length > 200 ? `<${v.length} b64>` : v)); console.log(s.length > 4000 ? s.slice(0, 4000) + "…" : s); };
const init = await rpc("initialize", { protocolVersion: "2025-06-18", capabilities: {}, clientInfo: { name: "e2e", version: "1" } });
show({ init: init.result?.serverInfo ?? init });
w.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
for (const c of calls) {
  if (c.sleep) { await new Promise((s) => setTimeout(s, c.sleep)); continue; }
  console.log(`>>> ${c.tool} ${JSON.stringify(c.args ?? {})}`);
  const args = JSON.parse(JSON.stringify(c.args ?? {}).replaceAll("{{projectId}}", vars.projectId ?? ""));
  const res = await rpc("tools/call", { name: c.tool, arguments: args });
  show(res.result ?? res);
  const m = JSON.stringify(res).match(/projectId[^A-Za-z0-9]+([A-Za-z0-9_-]+)/);
  if (m && !vars.projectId) vars.projectId = m[1];
  for (const [i, x] of (res.result?.content ?? []).entries()) if (x.type === "image") writeFileSync(`${c.tool}-${c.tag ?? ""}${i}.${x.mimeType.split("/")[1]}`, Buffer.from(x.data, "base64"));
}
w.end(); process.exit(0);

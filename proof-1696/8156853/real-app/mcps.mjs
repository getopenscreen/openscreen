// node mcps.mjs list | <tool> '<json>' : MCP over the app's socket (ud/mcp-app.json), JSON lines
import net from "node:net";
import { readFileSync } from "node:fs";
const { endpoint, token } = JSON.parse(readFileSync(new URL("./ud/mcp-app.json", import.meta.url)));
const [tool, args = "{}"] = process.argv.slice(2);
const s = net.connect(endpoint);
let buf = "", id = 0; const wait = new Map();
s.on("data", (d) => { buf += d; let i; while ((i = buf.indexOf("\n")) >= 0) { const m = JSON.parse(buf.slice(0, i)); buf = buf.slice(i + 1); wait.get(m.id)?.(m); } });
const rpc = (method, params) => new Promise((r) => { const my = ++id; wait.set(my, r); s.write(JSON.stringify({ jsonrpc: "2.0", id: my, method, params }) + "\n"); });
s.write(token + "\n");
await rpc("initialize", { protocolVersion: "2025-03-26", capabilities: {}, clientInfo: { name: "proof", version: "1" } });
s.write(JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" }) + "\n");
if (tool === "list") { const r = await rpc("tools/list", {}); for (const t of r.result.tools) console.log(t.name, "::", JSON.stringify(t.inputSchema).slice(0, +(process.env.W || 160))); }
else { const r = await rpc("tools/call", { name: tool, arguments: JSON.parse(args) }); console.log(JSON.stringify(r.result ?? r.error).slice(0, +(process.env.W || 3000))); }
s.end(); process.exit(0);

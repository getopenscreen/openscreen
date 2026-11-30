// node main-eval.mjs <js> : evaluates in the Electron main process through the inspector on 9285
const [t] = await (await fetch("http://127.0.0.1:9285/json")).json();
const ws = new WebSocket(t.webSocketDebuggerUrl);
await new Promise((r) => ws.addEventListener("open", r));
const expr = `(()=>{const require=process.mainModule?process.mainModule.require.bind(process.mainModule):globalThis.require;return ${process.argv[2]}})()`;
ws.addEventListener("message", (e) => { const m = JSON.parse(e.data); if (m.id === 1) { console.log(JSON.stringify(m.result?.result?.value ?? m.result ?? m.error)); process.exit(0); } });
ws.send(JSON.stringify({ id: 1, method: "Runtime.evaluate", params: { expression: expr, awaitPromise: true, returnByValue: true, includeCommandLineAPI: true } }));

# PR #1704 graphics proof status

Reviewed head 834baf233a2462636e1991db4225edd41ee8d587 against PR base 7949d409335c207508ea3abea48cd03183f4a9b3. The base contains the merge of #1651 (7147e822). The shared cursor code affects Linux, macOS and Windows. CI passed the Linux and macOS compositor tests and the Windows compositor check.

The required computer-use MCP was absent. No lease was taken and no interactive session was inspected. Linux and macOS session and GPU readiness remain unverified. A lease for the Windows desktop also requires owner consent.

## Outstanding real-app checks

- Compare decoded frames from an unaffected reference export with identical settings on base and head.
- Reproduce a clip cut after telemetry ends. Check that the earlier clip retains the smoothed endpoint and the later clip begins at the raw endpoint. Compare preview and export composition and cursor timing at matching program times, just before, at and after the cut.
- Include cuts within telemetry, hidden and idle cursor states, rotated clips and a sidecar rewrite between prefetch and playback. A prefetch miss can make clip advance parse and compare a long sidecar on the live render thread. Measure the transition as well as steady playback.
- On the same heavy project, compare export duration and preview FPS within 5% of base. Record frame time, seek latency, CPU, GPU and dropped frames, with machine and graphics backend.

All desktop checks were skipped. Evidence remains incomplete.

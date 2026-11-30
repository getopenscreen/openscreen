(() => { const t = window.__pf.t.slice(); window.__pf.t = [];
  if (t.length < 2) return { frames: t.length };
  const d = t.slice(1).map((x, i) => x - t[i]).sort((a, b) => a - b);
  const span = (t[t.length - 1] - t[0]) / 1000;
  const q = (p) => d[Math.min(d.length - 1, Math.floor(p * d.length))];
  return { frames: t.length, span_s: +span.toFixed(3), fps: +((t.length - 1) / span).toFixed(2), med_ms: +q(0.5).toFixed(2), p95_ms: +q(0.95).toFixed(2), max_ms: +d[d.length - 1].toFixed(1), gaps_over_50ms: d.filter((x) => x > 50).length };
})()

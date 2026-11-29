(() => {
  if (window.__pf) return "already";
  const pf = (window.__pf = { t: [] });
  const mark = (c) => { if (c && c.width >= 320) pf.t.push(performance.now()); };
  for (const [P, m] of [[CanvasRenderingContext2D.prototype, "drawImage"], [CanvasRenderingContext2D.prototype, "putImageData"], [ImageBitmapRenderingContext.prototype, "transferFromImageBitmap"]]) {
    const o = P[m];
    P[m] = function (...a) { mark(this.canvas); return o.apply(this, a); };
  }
  return "hooked";
})()

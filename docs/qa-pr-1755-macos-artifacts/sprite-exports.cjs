const fs = require("node:fs");
const path = require("node:path");
async function run() {
  for (const rev of ["base", "head"]) {
    const addon = require(path.resolve(rev, "electron/native/bin/darwin-arm64/compositor_view.node"));
    for (const variant of ["cut", "control"]) {
      const file = path.resolve("profiles", rev, "projects", "cursor_post_telemetry_" + variant + ".openscreen");
      const doc = JSON.parse(fs.readFileSync(file, "utf8"));
      const clips = doc.timeline.clips.map(c => ({
        screenPath: doc.assets[0].originalPath, webcamPath: "", sourceStartSec: c.sourceStartSec,
        sourceEndSec: c.sourceEndSec, webcamOffsetSec: 0, hasAudio: false
      }));
      const scene = {
        clips, layout: {preset: "no-webcam", webcamSize: 1, webcamShape: "rectangle", webcamMirror: false, webcamPosition: null, webcamReactiveZoom: false},
        effects: {padding: 0, blur: false, shadow: 0, roundnessFrac: 0, motionBlur: 0},
        background: {kind: "color", color: "#000000"}, zoomRegions: [],
        cursor: {show: true, size: 1, smoothing: 0.5, motionBlur: 0, clickBounce: 0, clipToBounds: false, theme: "default", cursorSprites: {arrow: {path: path.resolve(rev, "public/cursors/default/arrow.png"), hotspotX: 0.1, hotspotY: 0.1}}},
        output: {width: 480, height: 270, fps: 60}
      };
      const out = path.resolve("exports", "sprite-" + rev + "-" + variant + ".mp4");
      console.log(rev, variant, await addon.exportMulti(clips, out, JSON.stringify(scene), {...scene.output, codec: "h264"}));
      const frames = await addon.renderFrames(clips, JSON.stringify(scene), 60, [120,138,143,144,145], 480);
      for (const frame of frames) fs.writeFileSync(out + "." + frame.index + ".jpg", frame.jpeg);
    }
  }
}
run().catch(error => { console.error(error); process.exitCode = 1; });

# Building the Windows release

`npm run build:win` runs: WGC native helper (CMake + MSVC) → PaddleOCR service
(venv + PyInstaller) → tsc/vite → electron-builder NSIS.

## Requirements

- Node 22 + npm (repo `engines`)
- Visual Studio **Build Tools** with the C++ workload (`Microsoft.VisualStudio.Component.VC.Tools.x86.x64`) — `vswhere` finds it
- CMake on `PATH`, or point `CMAKE_EXE` at it (e.g. `pip install cmake`, then
  `CMAKE_EXE=C:\Users\<you>\AppData\Roaming\Python\Python311\Scripts\cmake.exe`)
- Python 3.11 for the OCR service venv (created automatically in
  `.venv-ocr-build`; pip wheels ≈ 2 GB on first run)

## MAX_PATH: build from a short path

PyInstaller copies `paddle/include/...` trees whose destination paths exceed
the Windows 260-character limit when the repo lives under a deep directory
(`FileNotFoundError` on a `.h` under
`_internal\paddle\include\paddle\phi\kernels\fusion\cutlass\...`). The fix is
to expose the repo at a short path for the build:

```bat
subst X: C:\path\to\very\long\openscreen
X:
set CMAKE_EXE=C:\Users\you\AppData\Roaming\Python\Python311\Scripts\cmake.exe
npm run build:native:win
npm run build:ocr:win
cd /d C:\path\to\very\long\openscreen
set ELECTRON_BUILDER_7Z_FILTER=BCJ
npx electron-builder --win --config electron-builder.json5 --config.npmRebuild=false
subst X: /d
```

- Run the **PyInstaller step from the short path** (a `subst` drive or a real
  short clone). A directory **junction is not enough** — Node resolves it back
  to the long real path (`import.meta.url`).
- Do **not** run `electron-builder` from a `subst` drive: app-builder-bin
  mangles drive-relative paths (`X:\release` becomes `elease\...` and the
  asar sanity check fails). The packaging step is fine from the long path or
  a junction — the PyInstaller output (`tools/ocr/dist/openscreen-ocr-service`)
  already exists on disk by then.

## Artifacts

`release/<version>/` — `Openscreen Setup <version>.exe`, `.blockmap`,
`latest.yml`. OpenScreen is an **internal app**: there is no publish
configuration and the in-app updater stays inert unless
`OPENSCREEN_UPDATE_FEED_URL` points at an internal feed. Distribute the
installer over the internal channel (SCP to `hs`, or the private Gitea
release for the current version). The old public feed files are archived
on `hs` at `/opt/openscreen-internal-releases/`.

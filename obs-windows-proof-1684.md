# Windows OBS Virtual Camera verification for PR #1684

Head: `4370852ae39cdc7671da389ca9656590f36d366c`

## Existing evidence

The Windows reviewer tested the earlier implementation at `73857758c` against its parent. The baseline recorded 742 camera samples in 24.7 seconds while the test-card counter stayed at 23. Two patched takes recorded 743 and 740 samples in 24.7 seconds with a moving counter and no freeze detected. The app take showed movement during recording and after resume. Both tracks ended at 28.834 seconds. These results establish that nominal sample cadence alone cannot detect the freeze. They do not measure unique-frame cadence, heavy-load performance, or export parity on the current head.

[Windows review](https://github.com/getopenscreen/openscreen/pull/1684#pullrequestreview-6095876397)

## CodeRabbit

The standard retry on December 5 and the second request both got an “already reviewed” response. The check was reported as skipped. The two permitted requests on this head are exhausted.

[First response](https://github.com/getopenscreen/openscreen/pull/1684#issuecomment-7436776340) · [Second response](https://github.com/getopenscreen/openscreen/pull/1684#issuecomment-7439529577)

## Windows access

The Windows GPU lease reached the owner's dashboard and expired after 20 minutes without a machine assignment. The CLI returned “no machine after 20m: the run left the queue.” No host was accessed. Independent frame updates, cadence, heavy-load performance, reference export identity and preview/export parity remain unverified. A new approved Windows session needs a running OBS Virtual Camera feed with a changing test pattern. The CLI export benchmark can measure export timing and decoded-frame identity. The real-app preview metrics and matched preview frame still require a permitted way to observe the running preview.

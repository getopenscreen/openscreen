# PR #1728 Windows Electron proof retry

GitHub reported candidate `e417c09a93285c5120c4ae0f268016b58f9439f7` and base `357ccfaabc57d652aae5098ac70c0f22fa0861c6`. These revisions were verified as PR metadata. Neither build ran in this retry.

The dedicated `windows-qa` desktop was held by the prerequisite `windows-1750-adapter-smoke` run at preflight. This retry was launched without the project computer-use tool, so it could not verify the authorized interactive session or operate the actual app even if the smoke test cleared. No lease was acquired.

Camera-gap cut and recovery, unaffected reference export pixel identity, same-instant preview/export agreement, and heavy-case export time, frame rate, frame time, seek latency, CPU, GPU and dropped frames were all skipped. There are no new measurements. Windows evidence remains pending.

[Previous Windows attempt](https://github.com/getopenscreen/openscreen/blob/dd89e007/technical-documentation/testing/pr-1728-windows-qa-be55.md)

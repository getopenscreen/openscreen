# OpenScreen PR demo offer

This opt-in experiment shows a suggestion in the local Codex or Claude Code client when that client successfully creates a GitHub pull request. The hook reads the tool result and asks the user before the existing OpenScreen demo skill does any work.

## Try it locally

Use Node.js and add the following hook to your local configuration. Merge the `PostToolUse` group into existing hooks if needed.

- **Codex** uses its user-level `hooks.json`. Review and trust this command in `/hooks`.
- **Claude Code** uses its user-level `settings.json`. For a test session, pass a separate file with `claude --settings <file>`.

Replace the example path with the absolute path to this checkout. Install and configure the OpenScreen plugin if you want to accept the offer and record a demo.

```json
{
  "hooks": {
    "PostToolUse": [
      {
        "matcher": "^(Bash|PowerShell|mcp__.*(create_pull_request|createPullRequest))$",
        "hooks": [
          {
            "type": "command",
            "command": "node \"/absolute/path/scripts/pr-demo-offer/offer.mjs\"",
            "timeout": 5
          }
        ]
      }
    ]
  }
}
```

Ask the client to create a PR using `gh pr create` or a GitHub MCP creation tool. The experiment recognizes a successful tool result with a GitHub PR URL. It covers PRs created in the configured session. The hook asks Codex to include the offer in its response. Claude Code displays the offer as a notice. The hook makes no network requests and starts no recording.

Run the parser tests with `npx vitest --run scripts/pr-demo-offer/offer.test.mjs`.

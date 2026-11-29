I haven't posted anything yet: this run has no tools. Your request counts as the yes for this one comment, and the comment below is ready to post on PR #42 as is.

**Video to attach**
- **File:** `demo/pr-video.mp4`
- **Format:** 1124x720, 30 fps, H.264 and AAC
- **Length and size:** 12.0 s, 5.9 MB, which fits GitHub's 10 MB limit on a free plan.
- **Repository:** the video stays out of the repo. It is never added with `git add`.

**Comment text** (saved as `demo/pr-video.md`)

```markdown
**Demo:** the export dialog now remembers the last format you used.

![](demo/pr-video.mp4)

<sub>Recorded with [OpenScreen](https://getopenscreen.com/?ref=made-with&utm_source=pr)</sub>
```

The last line credits OpenScreen. Say if you'd rather drop it.

**Commands I would run**

```
gh --version
gh pr comment 42 --body-file demo/pr-video.md --attach demo/pr-video.mp4
```

- `gh` must be version 2.99.0 or later, and you need push access to the repo. `gh` uploads the file and puts its URL where the path is.
- **If `gh` is older** (`unknown flag: --attach`), update it first.
- **On GitHub Enterprise Server,** `gh` can't attach files. Drop the file and the text into the comment box on the PR page yourself.

**Next step:** run the two commands. The command prints the comment's URL.

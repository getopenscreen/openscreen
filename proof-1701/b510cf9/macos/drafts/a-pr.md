**Ready to post, nothing posted yet.** The file `demo/pr-video.md` would contain:

```markdown
**Demo:** the export dialog now remembers the last format.

![](demo/pr-video.mp4)

<sub>Recorded with [OpenScreen](https://getopenscreen.com/?ref=made-with&utm_source=pr)</sub>
```

**Video:** `demo/pr-video.mp4`, 1092x720, 60 fps, 12.1 s, 9.0 MB. That is under the 10 MB free plan limit, so no re-export is needed.

**Credit line:** the last line credits OpenScreen. Say if you'd rather drop it.

**Command to run on your yes:**
`gh pr comment 42 --body-file demo/pr-video.md --attach demo/pr-video.mp4`

It needs `gh` 2.99.0 or later and push access to the repo. Shall I post it?

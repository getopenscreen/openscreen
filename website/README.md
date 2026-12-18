# OpenScreen docs site

Docusaurus 3 site. Lives in `website/` inside the monorepo. Deployed to Cloudflare (a Worker serving static assets, `wrangler.jsonc`) via `.github/workflows/docs.yml`. `www-redirect/` is a separate Worker that sends www.getopenscreen.com to the apex; it is deployed by hand.

## Develop

```sh
cd website
npm install
npm run dev      # http://localhost:3000/
```

## Build

```sh
npm run build    # outputs to website/build/
npm run serve    # serves the built site locally
```

## Type-check

```sh
npm run typecheck
```

## Notes

- Site URL: <https://getopenscreen.com/>, served from the domain root (`baseUrl: "/"`).

## OpenScreen 3 preview

`/v3/` and its translations look up the Windows x64 preview at build time.
Set `NATIVE_PREVIEW_NUMBER` in `src/lib/native-preview.ts` to match the native
GitHub pre-release. RC 1 uses the tag `0.0.0-native.3.0.0.rc.1` and
`OpenScreen-3-Windows-x64.zip`. Rebuild the site after publishing the ZIP.
The existing stable download buttons use their own release lookup.

The demo remains available while the tag is missing, the release is a draft,
the ZIP is incomplete, or GitHub is unreachable. The preview button then leads
to the availability section instead of a download.

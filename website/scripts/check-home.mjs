// Run against npm run serve after a full build. Playwright lives at the repo root.
// PORT=3038 PLAYWRIGHT_CHANNEL=chrome node scripts/check-home.mjs
import { chromium, expect } from "@playwright/test";

const baseURL = `http://127.0.0.1:${process.env.PORT || 3000}`;
const browser = await chromium.launch({ channel: process.env.PLAYWRIGHT_CHANNEL });
const languages = ["", "fr", "de", "es", "pt-br", "ja", "zh-cn", "zh-tw"];
const filmPath = "/film/OpenScreen-web.mp4";
const desktop = { width: 1360, height: 900 };

async function checkLocale(locale) {
	const path = locale ? `/${locale}/` : "/";
	const page = await browser.newPage({
		baseURL,
		colorScheme: "light",
		reducedMotion: "reduce",
		viewport: desktop,
	});
	const videos = [];
	page.on("request", (r) => {
		if (r.url().endsWith(".mp4")) videos.push(r.url());
	});
	const response = await page.goto(path);
	expect(response.status()).toBe(200);
	await expect(page.locator("h1")).toHaveText("OpenScreen");
	await expect(page.locator('a[href$="/ROADMAP.md"]')).toHaveCount(0);
	await expect(page.locator(".navbar__inner .navbar__title")).toHaveCSS("opacity", "0");
	await expect(page.locator("#demo a")).toHaveAttribute("href", filmPath);
	await expect(page.locator("#demo track")).toHaveAttribute("srclang", "en");
	await expect(
		page.locator('#download a[href="https://github.com/getopenscreen/openscreen"]'),
	).toHaveCount(1);

	await expect(page.locator(`footer a[href="${path}docs/guides/agent-demo/"]`)).toHaveCount(1);
	const install = `${path}docs/installation/`;
	await expect(page.locator(`#download a[href="${install}"]`)).toHaveCount(1);
	expect((await page.request.get(install)).status()).toBe(200);
	await expect(page.locator("body")).not.toContainText("Claude");
	const agentGuide = `${path}docs/guides/agent-demo/`;
	await expect(page.locator(`#coding-agents a[href="${agentGuide}"]`)).toHaveCount(1);
	expect((await page.request.get(agentGuide)).status()).toBe(200);
	const sections = await page.locator("main [id]").evaluateAll((nodes) => nodes.map((e) => e.id));
	const creatorGuide = `${path}docs/guides/product-demo-video/`;
	await expect(page.locator(`#record a[href="${creatorGuide}"]`)).toHaveCount(1);
	expect((await page.request.get(creatorGuide)).status()).toBe(200);
	await expect(page.locator("#coding-agents video")).toHaveCount(1);
	await expect(page.locator("#coding-agents video")).toHaveAccessibleName(/Atlas/);
	await expect(
		page.locator("#agent, #depth, #camera, #ship, #download-install, #showcase-title"),
	).toHaveCount(0);
	const order = ["demo", "record", "coding-agents", "download"];
	expect(sections.filter((id) => order.includes(id))).toEqual(order);
	await expect(page.locator("#download [data-platform-download]")).toHaveCount(1);
	await expect(
		page.locator("#editor, #editor-title, [data-recreation], [data-editor-timeline]"),
	).toHaveCount(0);

	const news = page.locator(".navbar__items .home-news-link");
	await news.press("Enter");
	await expect(page.getByRole("dialog")).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(news).toBeFocused();
	await page.setViewportSize({ width: 320, height: 680 });
	await page.evaluate(() => document.fonts.ready);
	await expect(news).toBeVisible();
	await news.click();
	await expect(page.getByRole("dialog")).toContainText("GPU");
	await expect(page.getByRole("dialog")).toContainText("Windows");
	await page.keyboard.press("Escape");
	await expect(news).toBeFocused();
	expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
	expect(
		await page
			.locator(".navbar__brand .navbar__title")
			.first()
			.evaluate((el) => el.scrollWidth <= el.clientWidth),
	).toBe(true);
	const menu = page.locator(".navbar__toggle");
	await menu.press("Enter");
	await expect(page.locator('.navbar-sidebar a[href$="/ROADMAP.md"]')).toHaveCount(0);
	await page.locator(".navbar-sidebar .home-news-link").press("Enter");
	await expect(page.getByRole("dialog")).toBeVisible();
	await page.keyboard.press("Escape");
	await expect(menu).toBeFocused();

	const tabs = page.locator("#record [role=tab]");
	await tabs.first().press("ArrowRight");
	await expect(tabs.nth(1)).toBeFocused();
	await expect(tabs.nth(1)).toHaveAttribute("aria-selected", "true");
	// The active clip's button is attached on the first intersection callback.
	const play = page.locator("#record-panel button");
	await expect(play).toBeVisible();
	await page.keyboard.press("Tab");
	await expect(play).toBeFocused();
	expect(videos).toEqual([]);
	await page.close();
	console.log(`${path} keyboard, mobile, links and reduced motion OK`);
}

async function checkExamples(viewport) {
	const page = await browser.newPage({ baseURL, viewport, colorScheme: "dark" });
	await page.goto("/fr/");
	await expect(page.locator("html")).toHaveAttribute("data-has-hydrated", "true");
	await expect(page.locator("#editor, [data-recreation], [data-editor-timeline]")).toHaveCount(0);
	await page.evaluate(() => document.fonts.ready);
	const film = await page.locator("#demo").boundingBox();
	const section = page.locator("#record");
	const gap = (await section.boundingBox()).y - film.y - film.height;
	expect(Math.abs(gap)).toBeLessThan(2);

	const clips = [
		["Zoom auto", "classic-zoom", "clics"],
		["Dispositions", "every-layout", "caméra"],
		["Transcription", "edit-by-transcript-fr", "phrase"],
	];
	const panel = section.getByRole("tabpanel");
	const video = panel.locator("video");
	const tabs = section.getByRole("tab");
	await panel.evaluate((el) => el.scrollIntoView({ block: "center", behavior: "instant" }));
	await expect(tabs).toHaveText(clips.map(([title]) => title));
	await expect(video).toHaveJSProperty("loop", false);
	await video.dispatchEvent("ended");
	await expect(tabs.nth(1)).toHaveAttribute("aria-selected", "true");
	for (const [title, name, caption] of clips) {
		const tab = section.getByRole("tab", { name: title, exact: true });
		await tab.click();
		await expect(video).toHaveCount(1);
		await expect(panel).toHaveAttribute("aria-labelledby", await tab.getAttribute("id"));
		await expect(panel.locator("p")).toContainText(caption);
		const poster = `/img/walkthrough/film-${name}`;
		await expect(panel.locator("img")).toHaveAttribute("src", `${poster}.jpg`);
		await expect(panel.locator("picture source")).toHaveAttribute("srcset", `${poster}.avif`);
		await expect(panel.locator("img")).toHaveJSProperty("naturalWidth", 1280);
		const local = name === "edit-by-transcript-fr";
		await expect(video.locator("source")).toHaveCount(local ? 1 : 2);
		for (const url of await video.locator("source").evaluateAll((els) => els.map((s) => s.src))) {
			expect(url).toContain(local ? `/video/${name}.mp4` : `/${name}-`);
		}
		await expect(video).toHaveJSProperty("loop", true);
		await video.dispatchEvent("ended");
		await expect(tab).toHaveAttribute("aria-selected", "true");
	}
	await page.close();
	console.log(`Matched all three tabs, captions, posters and video sources at ${viewport.width}px`);
}

async function checkAgent(viewport) {
	const page = await browser.newPage({ baseURL, viewport, colorScheme: "dark" });
	await page.goto("/fr/");
	await expect(page.locator("html")).toHaveAttribute("data-has-hydrated", "true");
	const agent = page.locator("#coding-agents");
	const video = agent.locator("video");
	const toggle = agent.getByRole("button");
	await expect(agent).toContainText("MCP");
	await expect(agent).not.toContainText(/Copier le prompt|Nuance\.mp4/);
	await expect(agent.locator("dialog, a[href$='.mp4']")).toHaveCount(0);
	await expect(video).toHaveCount(1);
	await expect(video).toHaveAccessibleName(/Atlas.*OpenScreen/);
	await expect(video).toHaveJSProperty("loop", true);
	await expect(video).toHaveJSProperty("muted", true);
	await expect(agent.locator("img")).toHaveAttribute("src", "/film/agent.jpg");
	await video.evaluate((v) => v.scrollIntoView({ block: "center", behavior: "instant" }));
	await expect(video.locator("source")).toHaveCount(1);
	await expect(video.locator("source")).toHaveAttribute("src", "/film/agent.mp4");
	await expect.poll(() => video.evaluate((v) => v.currentTime)).toBeGreaterThan(0);
	expect(await video.evaluate((v) => v.duration)).toBeCloseTo(15.5, 1);
	await expect(video).toHaveJSProperty("videoWidth", 1280);
	await expect(video).toHaveJSProperty("videoHeight", 720);
	const width = (await video.boundingBox()).width;
	expect(width / (await agent.boundingBox()).width).toBeGreaterThan(
		viewport.width < 960 ? 0.96 : 0.55,
	);
	await toggle.press("Enter");
	await expect(video).toHaveJSProperty("paused", true);
	await toggle.press("Space");
	await expect(video).toHaveJSProperty("paused", false);
	await page.evaluate(() => window.scrollTo({ top: 0, behavior: "instant" }));
	await expect(video).toHaveJSProperty("paused", true);
	await page.close();

	const reduced = await browser.newPage({ baseURL, viewport, reducedMotion: "reduce" });
	await reduced.goto("/fr/#coding-agents");
	const section = reduced.locator("#coding-agents");
	const player = section.locator("video");
	await expect(section.getByRole("button")).toBeVisible();
	await expect(section.locator("img")).toHaveJSProperty("naturalWidth", 1280);
	await expect(player.locator("source")).toHaveCount(0);
	await section.getByRole("button").click();
	await expect.poll(() => player.evaluate((v) => v.currentTime)).toBeGreaterThan(0);
	await reduced.close();
	console.log(
		`Single Atlas walkthrough, playback, keyboard and reduced motion at ${viewport.width}px OK`,
	);
}

async function checkPrompt() {
	for (const [path, source] of [
		["/", "home"],
		["/docs/guides/agent-demo/", "guide"],
		["/features/edit-video-with-claude/", "feature"],
	]) {
		const page = await browser.newPage({ baseURL, viewport: desktop, reducedMotion: "reduce" });
		await page.addInitScript(() => {
			Object.defineProperty(navigator, "clipboard", {
				value: {
					async writeText(text) {
						if (window.denyWrite) throw new Error("Permission denied");
						window.promptText = text;
					},
				},
			});
		});
		await page.goto(path);
		await expect(page.locator("html")).toHaveAttribute("data-has-hydrated", "true");
		await page.evaluate(() => document.fonts.ready);
		const root = page.locator(source === "home" ? "[data-home-hero]" : "main");
		const button = root.locator(`[data-demo-prompt="${source}"]`);
		const star = root.getByRole("link", { name: "Star on GitHub", exact: true });
		await expect(star).toBeHidden();
		const before = source === "home" ? await page.locator("#demo").boundingBox() : null;
		await button.press("Enter");
		await expect(star).toBeVisible();
		await expect(star).toHaveAttribute("href", "https://github.com/getopenscreen/openscreen");
		expect(await page.evaluate(() => window.promptText)).toContain("openscreen-mcp");
		await button.click();
		await expect(star).toHaveCount(1);
		if (before) expect((await page.locator("#demo").boundingBox()).y).toBe(before.y);
		await page.reload();
		await expect(page.locator("html")).toHaveAttribute("data-has-hydrated", "true");
		await page.evaluate(() => {
			window.denyWrite = true;
		});
		await button.click();
		const manual = root.locator("textarea");
		await expect(manual).toBeFocused();
		await expect(star).toBeHidden();
		await manual.dispatchEvent("copy");
		await expect(star).toBeVisible();
		await page.close();
	}
	console.log("Prompt copy, fallback and single GitHub invitation OK");
}

async function checkBrand() {
	const page = await browser.newPage({ baseURL, viewport: desktop, colorScheme: "dark" });
	await page.goto("/fr/");
	const wordmark = page.locator(".navbar__inner .navbar__title");
	const shortcut = page.locator(".navbar__inner .home-news-link");
	const logo = page.locator(".navbar__inner .navbar__logo");
	for (const width of [1360, 762, 375]) {
		await page.setViewportSize({ width, height: 800 });
		await page.evaluate(() => document.fonts.ready);
		await expect(wordmark).toHaveCSS("opacity", "0");
		await expect(shortcut).toBeVisible();
		await expect(logo).toBeVisible();
		const position = await logo.boundingBox();
		const scrollPastTitle = (distance) =>
			page.evaluate((offset) => {
				const bottom = document.querySelector("h1").getBoundingClientRect().bottom;
				const bar = document.querySelector(".navbar").getBoundingClientRect().bottom;
				window.scrollBy({ top: bottom - bar + offset, behavior: "instant" });
			}, distance);
		await scrollPastTitle(-8);
		await expect(wordmark).toHaveCSS("opacity", "0");
		await scrollPastTitle(8);
		await expect(wordmark).toHaveCSS("opacity", "1");
		if (width < 997) await expect(shortcut).toBeHidden();
		else await expect(shortcut).toBeVisible();
		await expect(wordmark).toHaveCSS("transition-duration", "0.2s");
		expect(await logo.boundingBox()).toEqual(position);
		await page.evaluate(() => window.scrollTo({ top: 0, behavior: "instant" }));
		await expect(wordmark).toHaveCSS("opacity", "0");
	}
	await page.emulateMedia({ reducedMotion: "reduce" });
	await expect(wordmark).toHaveCSS("transition-duration", "0s");
	await page.goto("/fr/docs/intro/");
	await expect(wordmark).toHaveCSS("opacity", "1");
	const roadmap = page.locator('aside a[href$="/ROADMAP.md"]');
	await page.locator(".navbar__toggle").click();
	await expect(page.locator('.navbar-sidebar a[href$="/ROADMAP.md"]')).toBeVisible();
	await page.keyboard.press("Escape");
	await page.setViewportSize(desktop);
	await expect(roadmap).toBeVisible();
	for (const route of ["/fr/docs/intro/", "/fr/"]) {
		await page.goto(route);
		await expect(page.locator("html")).toHaveAttribute("data-has-hydrated", "true");
		const cta = page.locator(
			route === "/fr/"
				? "[data-home-hero] [data-platform-download]"
				: ".navbar__inner .navbar-download-cta",
		);
		for (const colorScheme of ["dark", "light"]) {
			await page.emulateMedia({ colorScheme });
			await expect(page.locator("html")).toHaveAttribute("data-theme", colorScheme);
			await expect(logo.locator("img").first()).toHaveAttribute("src", "/fr/img/openscreen.svg");
			await expect(page.locator("footer img").first()).toHaveAttribute(
				"src",
				"/fr/img/openscreen.svg",
			);
			await expect(cta).toHaveCSS("background-color", "rgb(0, 156, 101)");
			await expect(cta).toHaveCSS("color", "rgb(10, 13, 18)");
		}
	}
	await page.close();
	console.log("Brand reveal on scroll, stable logo, reduced motion and docs OK");
}

async function checkFilm() {
	const page = await browser.newPage({ baseURL, viewport: desktop, colorScheme: "dark" });
	await page.goto("/");
	const preview = page.locator("#demo video[loop]");
	const movie = page.locator("#demo video[controls]");
	await expect(preview).toHaveJSProperty("paused", false);
	await expect(movie).not.toHaveAttribute("src", /.+/);
	await page.emulateMedia({ reducedMotion: "reduce" });
	await expect(preview).toHaveJSProperty("paused", true);
	const watch = page.locator("#demo a");
	await watch.press("Enter");
	await expect(movie).toHaveJSProperty("paused", false);
	await expect(movie).toHaveAttribute("src", filmPath);
	await expect.poll(() => movie.evaluate((v) => v.currentTime)).toBeGreaterThan(0);
	await expect
		.poll(() => movie.evaluate((v) => v.textTracks[0].cues?.length ?? 0))
		.toBeGreaterThan(0);
	await expect(movie).toBeFocused();
	await page.keyboard.press("Escape");
	await expect(movie).toHaveJSProperty("paused", true);
	await expect(watch).toBeFocused();
	await expect(preview).toHaveJSProperty("paused", true);
	await page.close();
	console.log("On-demand film, English captions and live motion changes OK");
}

async function checkStarInvitation(page, link) {
	// Keep the native download behavior, but never fetch an installer in a site test.
	const href = await link.getAttribute("href");
	await page.route(
		(url) => url.href === href,
		(route) =>
			route.fulfill({
				headers: { "Content-Disposition": 'attachment; filename="openscreen-test.txt"' },
				body: "download fixture",
			}),
	);
	const film = page.locator("#demo");
	await page.evaluate(() => document.fonts.ready);
	const before = (await film.boundingBox()).y;
	const [download] = await Promise.all([
		page.waitForEvent("download", { timeout: 5000 }),
		link.click(),
	]);
	expect(download.url()).toBe(href);
	await download.delete();
	const status = page.locator("[data-home-hero]").getByRole("status");
	await expect(status).toContainText("Thank you!");
	const star = status.getByRole("link", { name: "Star on GitHub" });
	await expect(star).toHaveAttribute("href", "https://github.com/getopenscreen/openscreen");
	await expect(star).toHaveAttribute("target", "_blank");
	await expect(star).toBeVisible();
	expect((await film.boundingBox()).y).toBe(before);
	await expect(page.locator("#download").getByRole("link", { name: "Star on GitHub" })).toHaveCount(
		1,
	);
}

async function checkDownloads() {
	const downloads = await browser.newPage({ baseURL });
	await downloads.goto("/download/");
	const native =
		(await downloads.locator('article a[href*="/releases/download/"][href$=".exe"]').count()) > 0 &&
		(await downloads.locator('article a[href*="microsoft.com"]').count()) === 0;
	await downloads.close();
	for (const [platform, architecture, expected] of [
		["Windows", "x86", native ? "windows" : "store"],
		["Windows", "arm", native ? null : "store"],
		["macOS", "arm", "macArm"],
		["macOS", "x86", native ? null : "macIntel"],
		["Linux", "x86", "appImage"],
		["Linux", "arm", null],
		["Android", "arm", null],
	]) {
		const page = await browser.newPage({ baseURL, viewport: desktop, reducedMotion: "reduce" });
		await page.addInitScript(
			({ platform, architecture }) => {
				Object.defineProperties(navigator, {
					platform: { value: platform },
					userAgent: { value: `Mozilla/5.0 (${platform})` },
					userAgentData: {
						value: {
							platform,
							mobile: platform === "Android",
							getHighEntropyValues: async () => ({ architecture }),
						},
					},
				});
			},
			{ platform, architecture },
		);
		await page.goto("/");
		await expect(page.locator("html")).toHaveAttribute("data-has-hydrated", "true");
		const primary = page.locator("[data-home-hero] [data-platform-download]");
		const reminder = page.locator("#download [data-platform-download]");
		const invitation = page.locator("[data-home-hero]").getByRole("status").locator("a");
		await expect(invitation).toBeHidden();
		await expect(reminder).toHaveAttribute("href", await primary.getAttribute("href"));
		if (!expected) {
			await expect(primary).toHaveAttribute("href", "/download/");
		} else {
			// A rate-limited GitHub lookup falls back to the full downloads page.
			const url = await primary.getAttribute("href");
			if (expected === "store" || url !== "/download/") {
				await expect(primary).toHaveAttribute("data-download-kind", expected);
				await expect(primary).toHaveAttribute(
					"href",
					expected === "store"
						? /^https:\/\/get\.microsoft\.com\/installer\//
						: /\/releases\/download\/v?\d+\.\d+\.\d+\//,
				);
				const chooser = page.locator("[data-home-hero] button[aria-expanded]");
				await chooser.press("Enter");
				await page.keyboard.press("Tab");
				await expect(page.locator('[data-home-hero] ul a[href="/download/"]')).toBeVisible();
				await page.keyboard.press("Escape");
				await expect(chooser).toBeFocused();
				await expect(invitation).toBeHidden();
				const option = page.locator("[data-home-hero] ul a[data-download-kind]").last();
				if (platform === "macOS" && architecture === "arm") {
					await chooser.press("Enter");
					await expect(invitation).toBeHidden();
					await checkStarInvitation(page, option);
					await expect(chooser).toHaveAttribute("aria-expanded", "false");
				} else {
					await checkStarInvitation(page, primary);
				}
			}
		}
		await page.close();
	}
	console.log("Platform downloads, keyboard chooser and GitHub invitation OK");
}

try {
	for (const locale of languages) await checkLocale(locale);
	await checkExamples(desktop);
	await checkExamples({ width: 375, height: 812 });
	await checkAgent(desktop);
	await checkAgent({ width: 375, height: 812 });
	await checkBrand();
	await checkPrompt();
	await checkDownloads();
	await checkFilm();
} finally {
	await browser.close();
}

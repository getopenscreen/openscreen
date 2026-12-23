// Run against the local production build (npm run serve). Playwright lives at the repo root.
import { chromium, expect } from "@playwright/test";

const browser = await chromium.launch({ channel: process.env.PLAYWRIGHT_CHANNEL });
try {
	const page = await browser.newPage({ colorScheme: "light" });
	const html = page.locator("html");
	const toggle = page.locator('.navbar [class*="colorModeToggle"] button');
	const check = async (choice, theme) => {
		await expect(html).toHaveAttribute("data-theme-choice", choice);
		await expect(html).toHaveAttribute("data-theme", theme);
	};

	await page.goto(`http://127.0.0.1:${process.env.PORT || 3000}/`);
	await expect(toggle).toBeEnabled();
	await check("system", "light");
	await page.emulateMedia({ colorScheme: "dark" });
	await check("system", "dark");

	await toggle.click();
	await check("light", "light");
	await page.reload();
	await check("light", "light");
	await toggle.click();
	await page.emulateMedia({ colorScheme: "light" });
	await check("dark", "dark");

	await toggle.click();
	await check("system", "light");
	await page.emulateMedia({ colorScheme: "dark" });
	await page.reload();
	await check("system", "dark");
} finally {
	await browser.close();
}

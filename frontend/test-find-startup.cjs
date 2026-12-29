const { chromium } = require("playwright");
const assert = require("node:assert/strict");
const { resolve } = require("node:path");

(async () => {
  const browser = await chromium.launch({ channel: "chrome" });
  try {
    const page = await browser.newPage();
    const gate = Promise.withResolvers();
    await page.route("http://localhost/**", async route => {
      const path = new URL(route.request().url()).pathname;
      if (path.startsWith("/api/")) return route.fulfill({ json: { ok: false } });
      if (path.endsWith("/monaco.bundle.js")) await gate.promise;
      await route.fulfill({ path: resolve(__dirname, "../crates/cli/ui", path.slice(1) || "index.html") });
    });
    await page.goto("http://localhost/", { waitUntil: "commit" });
    await page.waitForSelector("#findBtn");
    await page.keyboard.press("Control+Shift+f");
    gate.resolve();
    await page.waitForLoadState();
    for (const next of ["Control+Shift+f", "click", null]) {
      assert.equal(await page.evaluate(() => document.activeElement.id), "fifFindWhat");
      await page.keyboard.press("Escape");
      assert.equal(await page.isVisible("#findDialog"), false);
      if (next === "click") await page.click("#findBtn");
      else if (next) await page.keyboard.press(next);
    }
  } finally {
    await browser.close();
  }
})();

const assert = require("node:assert/strict");
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");

async function main() {
    const browser = await chromium.launch({
        headless: true,
        ...(process.env.BROWSER_EXECUTABLE
            ? { executablePath: process.env.BROWSER_EXECUTABLE }
            : { channel: process.env.PLAYWRIGHT_CHANNEL || "msedge" }),
    });
    try {
        const page = await browser.newPage({ viewport: { width: 220, height: 44 } });
        page.setDefaultTimeout(5000);
        const errors = [];
        page.on("pageerror", error => errors.push(error.message));
        const base = process.env.TEST_URL || "http://127.0.0.1:1421";
        let failReady = false;
        await page.route(`${base}/?toastGeneration=7`, async route => {
            const response = await route.fetch();
            const boot = `<script type="module">
                import { mockIPC, mockWindows } from '/node_modules/@tauri-apps/api/mocks.js';
                import { emit } from '/node_modules/@tauri-apps/api/event.js';
                window.calls = [];
                window.emitTestEvent = emit;
                mockWindows('url-toast');
                mockIPC((cmd, args) => {
                    window.calls.push({ cmd, args });
                    if (cmd === 'url_toast_ready') {
                        if (${failReady}) return Promise.reject(new Error('Initialization failed'));
                        return new Promise(resolve => {
                            window.finishReady = () => resolve({ url: 'https://example.com/initial', revision: 1 });
                        });
                    }
                    if (cmd === 'plugin:opener|open_url') {
                        return new Promise(resolve => { window.finishOpen = resolve; });
                    }
                    return null;
                }, { shouldMockEvents: true });
                await import('/src/main.tsx');
            </script>`;
            await route.fulfill({
                response,
                body: (await response.text()).replace(/<script type="module" src="\/src\/main\.tsx(?:\?[^"]*)?"><\/script>/, boot),
            });
        });
        await page.goto(`${base}/?toastGeneration=7`);
        await page.waitForFunction(() => Boolean(window.finishReady));
        assert.equal(await page.evaluate(() => window.calls.find(c => c.cmd === "url_toast_ready").args.generation), 7);
        // A newer event may arrive before the initialization command's response.
        await page.evaluate(async () => {
            await window.emitTestEvent("url-toast://show", { url: "https://example.com/latest", revision: 2 });
            window.finishReady();
        });
        await page.getByText("example.com/latest", { exact: true }).waitFor();
        assert.equal(await page.getByText("example.com/initial", { exact: true }).count(), 0);
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "plugin:window|show"));
        assert.equal(await page.evaluate(() => window.calls.some(c => c.cmd === "get_config")), false,
            "The toast must not mount the main application");
        const open = page.getByRole("button", { name: "打开", exact: true });
        await open.click();
        assert.equal(await open.isDisabled(), true);
        await page.evaluate(() => window.finishOpen());
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "plugin:window|close"));
        assert.equal(await page.evaluate(() => window.calls.some(c => c.cmd === "plugin:window|hide")), false);
        assert.equal(await page.evaluate(() => window.calls.filter(c => c.cmd === "plugin:opener|open_url").length), 1);
        assert.equal(await page.evaluate(() => window.calls.find(c => c.cmd === "plugin:opener|open_url").args.url),
            "https://example.com/latest");
        assert.deepEqual(errors, []);
        failReady = true;
        await page.reload();
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "plugin:window|close"));
        assert.equal(await page.evaluate(() => window.calls.some(c => c.cmd === "plugin:window|show")), false);
        assert.deepEqual(errors, []);
        console.log("PASS URL toast: handshake, latest revision, isolated root, open once, close instead of hide, initialization failure");
    } finally {
        await browser.close();
    }
}
main().catch(error => { console.error(error); process.exitCode = 1; });

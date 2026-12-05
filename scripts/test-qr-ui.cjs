const assert = require("node:assert/strict");
const { mkdir } = require("node:fs/promises");
const { chromium } = require(process.env.PLAYWRIGHT_MODULE || "playwright");

async function main() {
    const browser = await chromium.launch({
        headless: true,
        ...(process.env.BROWSER_EXECUTABLE
            ? { executablePath: process.env.BROWSER_EXECUTABLE }
            : { channel: "msedge" }),
    });
    try {
        const page = await browser.newPage({ viewport: { width: 400, height: 500 } });
        page.setDefaultTimeout(10_000);
        await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
        const errors = [];
        page.on("pageerror", error => errors.push(error.message));
        const base = process.env.TEST_URL || "http://127.0.0.1:1421";
        await page.route(url => url.origin === base && url.pathname === "/", async route => {
            const response = await route.fetch();
            const html = await response.text();
            const boot = `<script type="module">
                import { mockIPC, mockWindows } from '/node_modules/@tauri-apps/api/mocks.js';
                import { FALLBACK_BOOTSTRAP } from '/src/lib/constants.ts';
                const params = new URLSearchParams(location.search);
                localStorage.setItem('trayclip-locale', params.get('locale') || 'zh-CN');
                localStorage.setItem('trayclip-theme', params.get('theme') || 'light');
                window.calls = [];
                window.qrMode = params.get('mode') || 'success';
                window.pendingQr = [];
                window.pendingCopies = [];
                window.loadingDelays = [];
                new MutationObserver(() => {
                    if (document.querySelector('[role="dialog"] [role="status"]')) {
                        window.loadingDelays.push(performance.now() - window.qrStarted);
                    }
                }).observe(document.documentElement, { childList: true, subtree: true });
                const write = navigator.clipboard.writeText.bind(navigator.clipboard);
                navigator.clipboard.writeText = text => window.failCopy
                    ? Promise.reject(new Error('Clipboard unavailable'))
                    : window.delayCopy ? new Promise((resolve, reject) => window.pendingCopies.push({
                        finish: () => write(text).then(resolve), reject,
                    })) : write(text);
                const clips = ['image', 'file_paths', 'plain_text'].map((type, i) => ({
                    id: i + 1, content_type: type, preview: 'Example', summary: 'Example',
                    preview_truncated: false, has_url: false,
                    image_path: type === 'image' ? 'C:\\\\data\\\\images\\\\qr.png' : null,
                    file_paths: type === 'file_paths' ? ['C:\\\\photo.jpg'] : [],
                    source_app: '', source_identity: null, is_pinned: false, is_truncated: false,
                    group_id: null, created_at: new Date().toISOString(), updated_at: new Date().toISOString(), last_used_at: null,
                }));
                mockWindows('main');
                mockIPC((cmd, args) => {
                    window.calls.push({ cmd, args });
                    if (cmd === 'get_config') return FALLBACK_BOOTSTRAP;
                    if (cmd === 'list_groups') return [];
                    if (cmd === 'list_clips') return { items: clips, total: clips.length, has_more: false };
                    if (cmd === 'allow_image_preview') return false;
                    if (cmd === 'plugin:app|version') return '0.3.5';
                    if (cmd === 'recognize_qr_codes') {
                        window.qrStarted = performance.now();
                        if (window.qrMode === 'pending') return new Promise(resolve => window.pendingQr.push(resolve));
                        if (window.qrMode === 'fail') throw 'qr_too_large';
                        if (window.qrMode === 'empty') return [];
                        return ['https://example.com/path?x=1', '你好 TrayClip',
                            'javascript:alert(1)', 'WIFI:T:WPA;S:Example;P:password;;'];
                    }
                    if (cmd === 'plugin:opener|open_url' && window.failOpen) throw new Error('Cannot open browser');
                    return null;
                }, { shouldMockEvents: true });
                await import('/src/main.tsx');
            </script>`;
            await route.fulfill({ response, body: html.replace(/<script type="module" src="\/src\/main\.tsx(?:\?[^"]*)?"><\/script>/, boot) });
        });
        await page.goto(base);
        const cards = page.locator("[data-clip-card]");
        await cards.first().waitFor();
        for (const index of [1, 2]) {
            await cards.nth(index).click({ button: "right" });
            assert.equal(await page.getByRole("menuitem", { name: "扫码识别" }).count(), 0);
            await page.keyboard.press("Escape");
        }
        const open = async (name = "扫码识别") => {
            await cards.first().click({ button: "right" });
            assert.equal(await page.getByRole("menuitem").first().innerText(),
                name === "扫码识别" ? "复制" : "Copy");
            for (const item of await page.getByRole("menuitem").all()) {
                assert.equal(await item.locator("svg").count(), 1, "Every menu action has an icon");
            }
            await page.getByRole("menuitem", { name, exact: true }).click();
        };
        await open();
        const dialog = page.getByRole("dialog");
        const results = dialog.locator("[data-qr-result]");
        await results.first().waitFor();
        assert.equal(await results.count(), 4);
        assert.equal(await dialog.getByRole("button", { name: "重试", exact: true }).count(), 0);
        assert.deepEqual(await page.evaluate(() => window.loadingDelays), [],
            "Fast recognition should not flash a loading message");
        assert.equal(await page.evaluate(() => window.calls.filter(c => c.cmd.includes("open_url")).length), 0,
            "Decoding must never open links automatically");
        const request = await page.evaluate(() => window.calls.find(c => c.cmd === "recognize_qr_codes").args);
        assert.deepEqual(request, { clipId: 1, imagePath: "C:\\data\\images\\qr.png" });
        assert.equal(await dialog.getByRole("button", { name: "打开", exact: true }).count(), 1,
            "Only complete HTTP(S) payloads can be opened, not scripts or Wi-Fi payloads");
        await page.evaluate(() => { window.delayCopy = true; });
        await results.nth(1).getByRole("button", { name: "复制", exact: true }).click();
        await results.nth(1).getByRole("textbox").fill("尚未复制的新内容");
        await page.evaluate(() => window.pendingCopies.shift().finish());
        assert.equal(await page.evaluate(() => navigator.clipboard.readText()), "你好 TrayClip");
        assert.equal(await results.nth(1).getByRole("button", { name: "复制", exact: true }).count(), 1,
            "An older copy completion must not mark edited text as copied");
        await results.nth(1).getByRole("button", { name: "复制", exact: true }).click();
        await results.nth(1).getByRole("textbox").fill("再次编辑");
        await page.evaluate(() => { window.pendingCopies.shift().reject(new Error("Old failure")); });
        assert.equal(await dialog.getByRole("alert").count(), 0,
            "An older copy failure must not update the edited result");
        await page.evaluate(() => { window.delayCopy = false; });
        await results.nth(1).getByRole("textbox").fill("编辑后的二维码内容");
        await results.nth(1).getByRole("button", { name: "复制", exact: true }).click();
        assert.equal(await page.evaluate(() => navigator.clipboard.readText()), "编辑后的二维码内容");
        await page.evaluate(() => { window.failCopy = true; });
        await results.first().getByRole("button", { name: "复制", exact: true }).click();
        await dialog.getByRole("alert").waitFor();
        await page.evaluate(() => { window.failCopy = false; window.failOpen = true; });
        await dialog.getByRole("button", { name: "打开", exact: true }).click();
        await page.getByText("无法打开链接，请复制后手动打开。", { exact: true }).waitFor();
        await page.evaluate(() => { window.failOpen = false; });
        await dialog.getByRole("button", { name: "打开", exact: true }).click();
        assert.equal(await page.evaluate(() => window.calls.filter(c => c.cmd.includes("open_url")).at(-1).args.url),
            "https://example.com/path?x=1");
        await mkdir("docs/ui-qa", { recursive: true });
        for (const width of [320, 400]) {
            await page.setViewportSize({ width, height: 500 });
            await page.screenshot({ path: `docs/ui-qa/qr-${width}.png` });
            const box = await dialog.boundingBox();
            assert.ok(box.x >= 0 && box.x + box.width <= width);
            assert.ok(box.y >= 0 && box.y + box.height <= 500);
            assert.equal(await dialog.evaluate(element => element.scrollWidth <= element.clientWidth), true);
        }
        await page.keyboard.press("Escape");
        await dialog.waitFor({ state: "detached" });
        await page.evaluate(() => { window.qrMode = "empty"; });
        await open();
        await page.getByText("未检测到可识别的二维码。", { exact: true }).waitFor();
        assert.equal(await dialog.getByRole("button", { name: "复制", exact: true }).count(), 0);
        await page.keyboard.press("Escape");
        await page.evaluate(() => { window.qrMode = "fail"; });
        await open();
        await dialog.getByRole("alert").waitFor();
        await page.getByText("图片过大，请使用不超过 4096 × 4096 像素、32 MiB 的 PNG 图片。", { exact: true }).waitFor();
        assert.equal(await dialog.getByRole("button", { name: "重试", exact: true }).count(), 0);
        await page.keyboard.press("Escape");
        await page.evaluate(() => { window.qrMode = "success"; });
        await open();
        await results.first().waitFor();
        await page.keyboard.press("Escape");
        await page.evaluate(() => { window.qrMode = "pending"; });
        await open();
        await dialog.getByRole("status").waitFor();
        assert.ok(await page.evaluate(() => window.loadingDelays[0] >= 280),
            "Slow recognition should wait about 300ms before displaying progress");
        await page.keyboard.press("Escape");
        await dialog.waitFor({ state: "detached" });
        await page.evaluate(() => { window.qrMode = "success"; });
        await open();
        await results.first().waitFor();
        await page.evaluate(() => window.pendingQr.forEach(resolve => resolve(["stale result"])));
        assert.equal(await dialog.getByText("stale result").count(), 0);
        await page.goto(`${base}/?locale=en&theme=dark`);
        await cards.first().waitFor();
        await open("Scan code");
        await results.first().waitFor();
        await page.getByRole("dialog", { name: "Scan results" }).waitFor();
        await page.screenshot({ path: "docs/ui-qa/qr-dark-en.png" });
        assert.deepEqual(errors, []);
        console.log("QR UI: menu icons, no retry, delayed loading, multiple editable results, copy/open safety, empty/error, close/reopen, bilingual and narrow layouts passed");
    } finally {
        await browser.close();
    }
}
main().catch(error => { console.error(error); process.exitCode = 1; });

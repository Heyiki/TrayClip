const assert = require("node:assert/strict");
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
        const errors = [];
        page.on("pageerror", error => errors.push(error.message));
        await page.addInitScript(() => Object.defineProperty(navigator, "platform", { value: "Win32" }));
        const base = process.env.TEST_URL || "http://127.0.0.1:1421";
        await page.route(`${base}/`, async route => {
            const response = await route.fetch();
            const html = await response.text();
            const boot = `<script type="module">
                import { mockIPC, mockWindows } from '/node_modules/@tauri-apps/api/mocks.js';
                import { FALLBACK_BOOTSTRAP } from '/src/lib/constants.ts';
                window.calls = [];
                const source = { platform: 'windows', identifier: 'C:\\\\Apps\\\\Vault.exe', name: 'Vault' };
                let settings = { ...FALLBACK_BOOTSTRAP.settings, excluded_apps: [] };
                const clips = [source, null].map((identity, i) => ({
                    id: i + 1, content_type: 'plain_text', preview: 'Record ' + i, summary: 'Record ' + i,
                    preview_truncated: false, has_url: false, image_path: null, file_paths: [],
                    source_app: 'Vault', source_identity: identity, is_pinned: false, is_truncated: false,
                    group_id: null, created_at: new Date().toISOString(), updated_at: new Date().toISOString(), last_used_at: null,
                }));
                mockWindows('main');
                mockIPC((cmd, args) => {
                    window.calls.push({ cmd, args });
                    if (cmd === 'get_config') return { settings, hotkeys: FALLBACK_BOOTSTRAP.hotkeys };
                    if (cmd === 'list_groups') return [];
                    if (cmd === 'list_clips') return { items: clips, total: 2, has_more: false };
                    if (cmd === 'plugin:app|version') return '0.3.4';
                    if (cmd === 'update_capture_exclusions') {
                        if (window.failSave) throw new Error('Database unavailable');
                        settings = { ...settings, excluded_apps: args.apps };
                        return settings;
                    }
                    return null;
                }, { shouldMockEvents: true });
                await import('/src/main.tsx');
            </script>`;
            await route.fulfill({ response, body: html.replace(/<script type="module" src="\/src\/main\.tsx(?:\?[^"]*)?"><\/script>/, boot) });
        });
        await page.goto(base);
        const cards = page.locator("[data-clip-card]");
        await cards.first().waitFor();
        await cards.nth(1).click({ button: "right" });
        assert.equal(await page.getByRole("menuitem", { name: "停止采集此应用" }).count(), 0);
        await page.keyboard.press("Escape");
        await cards.first().click({ button: "right" });
        const menu = page.getByRole("menu");
        const items = menu.getByRole("menuitem");
        assert.equal(await items.first().innerText(), "复制", "Copy should be the first action");
        assert.equal(await items.last().innerText(), "停止采集此应用",
            "Application capture settings should follow content actions");
        assert.equal(await items.last().evaluate(element =>
                element.previousElementSibling?.getAttribute("role")), "separator",
            "Application capture settings should be separated from content actions");
        await page.getByRole("menuitem", { name: "停止采集此应用" }).click();
        await page.getByRole("alertdialog").waitFor();
        await page.getByRole("button", { name: "取消", exact: true }).click();
        assert.equal(await page.evaluate(() => window.calls.filter(c => c.cmd === "update_capture_exclusions").length), 0);
        await cards.first().click({ button: "right" });
        await page.getByRole("menuitem", { name: "停止采集此应用" }).click();
        await page.getByRole("button", { name: "确认", exact: true }).click();
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_capture_exclusions"));
        await page.getByRole("alertdialog").waitFor({ state: "detached" });
        assert.equal(await page.evaluate(() => window.calls.filter(c => c.cmd === "get_config").length), 1,
            "Exclusion saves should apply the returned settings without reloading configuration");
        await cards.first().waitFor();
        assert.equal(await cards.count(), 2);
        const openSettings = async () => {
            await page.getByRole("button", { name: "设置", exact: true }).click();
            await page.getByRole("menuitem", { name: "设置", exact: true }).click();
        };
        await openSettings();
        await page.getByRole("tab", { name: "剪贴板", exact: true }).click();
        const rules = page.locator("[data-excluded-app]");
        assert.equal(await rules.count(), 0, "Settings should not render the application list inline");
        const trigger = page.getByRole("button", { name: "添加应用", exact: true });
        await trigger.click();
        const dialog = page.getByRole("dialog", { name: "采集排除", exact: true });
        await dialog.waitFor();
        await rules.first().waitFor();
        assert.equal(await rules.count(), 1);
        assert.ok((await rules.first().innerText()).includes("Vault"));
        const input = page.getByRole("textbox", { name: "应用标识" });
        await input.fill("Vault.exe");
        await dialog.getByRole("button", { name: "添加应用", exact: true }).click();
        await page.getByRole("alert").waitFor();
        assert.equal(await rules.count(), 1);
        await input.fill("C:\\Other\\Editor.exe");
        await dialog.getByRole("button", { name: "添加应用", exact: true }).click();
        await page.waitForFunction(() => document.querySelectorAll("[data-excluded-app]").length === 2);
        await input.fill("c:/other/EDITOR.EXE");
        await dialog.getByRole("button", { name: "添加应用", exact: true }).click();
        assert.equal(await rules.count(), 2);
        await page.evaluate(() => { window.failSave = true; });
        await rules.first().getByRole("button").click();
        await page.getByRole("alert").waitFor();
        assert.equal(await rules.count(), 2);
        await page.evaluate(() => { window.failSave = false; });
        await rules.first().getByRole("button").click();
        await page.waitForFunction(() => document.querySelectorAll("[data-excluded-app]").length === 1);
        for (let i = 0; i < 15; i++) {
            await input.fill(`C:\\Apps\\App${i}.exe`);
            await dialog.getByRole("button", { name: "添加应用", exact: true }).click();
            await page.waitForFunction(count => document.querySelectorAll("[data-excluded-app]").length === count, i + 2);
        }
        const bounds = await dialog.boundingBox();
        assert.ok(bounds.y >= 0 && bounds.y + bounds.height <= 500, "Modal must fit the app window");
        const scrollable = await rules.last().evaluate(element => {
            let parent = element.parentElement;
            while (parent && parent.getAttribute("role") !== "dialog") {
                if (parent.scrollHeight > parent.clientHeight && /auto|scroll/.test(getComputedStyle(parent).overflowY)) {
                    parent.scrollTop = parent.scrollHeight;
                    return parent.scrollTop > 0;
                }
                parent = parent.parentElement;
            }
            return false;
        });
        assert.ok(scrollable, "Long exclusion lists should scroll inside the modal");
        if (process.env.UI_SCREENSHOT) await page.screenshot({ path: process.env.UI_SCREENSHOT });
        await page.setViewportSize({ width: 320, height: 400 });
        await page.waitForFunction(() => {
            const rect = document.querySelector("[role='dialog']").getBoundingClientRect();
            return rect.y >= 0 && rect.bottom <= window.innerHeight;
        });
        const narrowBounds = await dialog.boundingBox();
        assert.ok(narrowBounds.x >= 0 && narrowBounds.x + narrowBounds.width <= 320);
        assert.ok(narrowBounds.y >= 0 && narrowBounds.y + narrowBounds.height <= 400);
        await input.fill("C:\\Apps\\Narrow.exe");
        await dialog.getByRole("button", { name: "添加应用", exact: true }).click();
        await page.waitForFunction(() => document.querySelectorAll("[data-excluded-app]").length === 17);
        await page.keyboard.press("Escape");
        await dialog.waitFor({ state: "detached" });
        assert.equal(await rules.count(), 0);
        assert.equal(await trigger.evaluate(element => element === document.activeElement), true);
        await page.getByRole("button", { name: "切换语言", exact: true }).click();
        await page.getByText("Capture Exclusions", { exact: true }).waitFor();
        assert.deepEqual(errors, []);
        console.log("Capture exclusions: context menu, validation, save errors, scrollable modal, focus return and English passed");
    } finally {
        await browser.close();
    }
}
main().catch(error => { console.error(error); process.exitCode = 1; });

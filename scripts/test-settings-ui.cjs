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
                let settings = { ...FALLBACK_BOOTSTRAP.settings, excluded_apps: [] };
                let hotkeys = FALLBACK_BOOTSTRAP.hotkeys;
                mockWindows('main');
                mockIPC(async (cmd, args) => {
                    window.calls.push({ cmd, args });
                    if (cmd === 'transfer_action' && sessionStorage.getItem('runningTransfer')) {
                        return { installed: true, present: true, running: true, deviceId: 'abcd'.repeat(16),
                            config: { name: 'Desktop', dir: 'Downloads', enabled: true, trusted: {} } };
                    }
                    if (cmd === 'get_config') return { settings, hotkeys };
                    if (cmd === 'list_groups') return [];
                    if (cmd === 'list_clips') return { items: [], total: 0, has_more: false };
                    if (cmd === 'plugin:app|version') return '0.3.4';
                    if (cmd === 'update_settings') {
                        if (window.failNextSave) { window.failNextSave = false; throw new Error('Database unavailable'); }
                        if (window.holdNextSave) {
                            window.holdNextSave = false;
                            await new Promise(resolve => { window.releaseSave = resolve; });
                        }
                        settings = { ...args.payload, excluded_apps: settings.excluded_apps,
                            llm_model: args.payload.llm_model.trim() };
                        return settings;
                    }
                    if (cmd === 'update_capture_exclusions') {
                        settings = { ...settings, excluded_apps: args.apps }; return settings;
                    }
                    if (cmd === 'update_hotkey_setting') {
                        const next = { action_key: args.actionKey, hotkey_value: args.hotkeyValue };
                        hotkeys = [next]; return next;
                    }
                    if (cmd === 'plugin:dialog|save') return 'C:\\\\Backups\\\\preview.zip';
                    return null;
                }, { shouldMockEvents: true });
                await import('/src/main.tsx');
            </script>`;
            await route.fulfill({ response, body: html.replace(/<script type="module" src="\/src\/main\.tsx(?:\?[^"]*)?"><\/script>/, boot) });
        });
        await page.goto(base);
        const openSettings = async () => {
            await page.getByRole("button", { name: "设置", exact: true }).click();
            await page.getByRole("menuitem", { name: "设置", exact: true }).click();
        };
        // F5 rebuilds the webview without a second ready event from the live helper.
        await page.evaluate(() => sessionStorage.setItem("runningTransfer", "1"));
        await page.reload();
        await openSettings();
        await page.getByRole("tab", { name: "数据", exact: true }).click();
        assert.equal(await page.getByRole("switch", { name: "局域网互传" }).getAttribute("aria-checked"), "true");
        assert.ok(await page.getByRole("button", { name: "局域网互传" }).isVisible());
        await page.evaluate(() => sessionStorage.removeItem("runningTransfer"));
        await page.reload();
        await openSettings();
        const tabs = page.getByRole("tab");
        await tabs.first().waitFor();
        assert.equal(await tabs.count(), 4, "Settings must be split into four categories");
        const general = page.getByRole("tab", { name: "常规", exact: true });
        const clipboard = page.getByRole("tab", { name: "剪贴板", exact: true });
        const ai = page.getByRole("tab", { name: "AI", exact: true });
        const data = page.getByRole("tab", { name: "数据", exact: true });
        assert.equal(await general.getAttribute("aria-selected"), "true");
        const panel = () => page.getByRole("tabpanel");
        assert.equal(await panel().count(), 1);
        assert.equal(await page.getByRole("spinbutton").count(), 0);
        const screenshot = async suffix => {
            if (process.env.UI_SCREENSHOT) {
                await page.evaluate(() => Promise.all(document.getAnimations()
                    .filter(animation => animation.effect?.getComputedTiming().iterations !== Infinity)
                    .map(animation => animation.finished.catch(() => {}))));
                await page.screenshot({ path: process.env.UI_SCREENSHOT.replace(/(\.[^.]+)$/, `-${suffix}$1`) });
            }
        };
        await screenshot("general");
        const winV = page.getByRole("switch", { name: "接管 Win + V", exact: true });
        assert.equal(await winV.getAttribute("aria-checked"), "false");
        await winV.click();
        await page.locator('#settings-win-v[aria-checked="true"]').waitFor();
        assert.equal(await page.evaluate(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.intercept_win_v)), true);
        await winV.click();
        await page.locator('#settings-win-v[aria-checked="false"]').waitFor();
        await page.getByText("Ctrl+Shift+V", { exact: true }).click();
        await page.getByText("按下快捷键...", { exact: true }).waitFor();
        await page.keyboard.press("Control+Alt+k");
        await page.getByText("Ctrl+Alt+K", { exact: true }).waitFor();
        assert.equal(await page.evaluate(() => window.calls.filter(c => c.cmd === "get_config").length), 1,
            "Hotkey saves should update local configuration without fetching it again");
        await page.getByRole("button", { name: "恢复默认", exact: true }).click();
        await page.getByText("Ctrl+Shift+V", { exact: true }).waitFor();
        const startup = page.getByRole("switch", { name: "开机自动启动", exact: true });
        await page.evaluate(() => { window.failNextSave = true; });
        await startup.click();
        await page.getByRole("status").filter({ hasText: "设置保存失败" }).waitFor();
        assert.equal(await startup.getAttribute("aria-checked"), "false", "Rejected saves must not leave an unsaved value on screen");
        await page.getByRole("switch", { name: "开机自动启动", exact: true }).click();
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.launch_on_startup));
        await page.waitForFunction(() => document.querySelector("#settings-startup")?.getAttribute("aria-checked") === "true");
        assert.equal(await page.getByRole("status").count(), 0, "A successful save clears the prior error");
        await page.getByRole("combobox", { name: "窗口呼出位置", exact: true }).click();
        await page.getByRole("option", { name: "跟随鼠标", exact: true }).click();
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.panel_position === "follow_mouse"));
        await page.evaluate(() => { window.holdNextSave = true; });
        await startup.click();
        await page.waitForFunction(() => typeof window.releaseSave === "function");

        await clipboard.click();
        const retention = page.getByRole("spinbutton", { name: "历史记录保留条数", exact: true });
        await retention.fill("250");
        await page.getByRole("button", { name: "应用", exact: true }).click();
        await page.evaluate(() => window.releaseSave());
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.retention_limit === 250));
        await general.click();
        await page.waitForFunction(() => document.querySelector("#settings-startup")?.getAttribute("aria-checked") === "false");
        assert.equal(await startup.getAttribute("aria-checked"), "false", "Queued field saves must not restore an older settings snapshot");
        await clipboard.click();
        assert.equal(await retention.inputValue(), "250", "A delayed earlier response must not undo a later retention change");
        await page.getByRole("switch", { name: "暂停采集剪贴板", exact: true }).click();
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.pause_capture));
        await page.getByRole("button", { name: "添加应用", exact: true }).click();
        await page.getByRole("dialog", { name: "采集排除", exact: true }).waitFor();
        await page.keyboard.press("Escape");
        await page.getByRole("dialog").waitFor({ state: "detached" });
        assert.equal(await clipboard.getAttribute("aria-selected"), "true");
        if (process.env.UI_SCREENSHOT) await page.screenshot({ path: process.env.UI_SCREENSHOT });

        await ai.click();
        const apiUrl = page.getByRole("textbox", { name: "API 地址", exact: true });
        assert.equal(await apiUrl.isDisabled(), true);
        await page.getByRole("switch", { name: "启用 AI 增强", exact: true }).click();
        assert.equal(await apiUrl.isEnabled(), true);
        await apiUrl.fill("https://example.com/v1");
        // Switching categories must flush the current editor before its panel unmounts.
        await general.click();
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.llm_api_url === "https://example.com/v1"));
        await ai.click();
        assert.equal(await apiUrl.inputValue(), "https://example.com/v1");
        const model = page.getByRole("textbox", { name: "模型名称", exact: true });
        await model.fill("example-model");
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.llm_model === "example-model"));
        await model.fill("  normalized-model  ");
        await page.waitForFunction(() => document.querySelector("#settings-model")?.value === "normalized-model");
        await page.evaluate(() => { window.holdNextSave = true; });
        await model.fill("older-model");
        await page.waitForFunction(() => typeof window.releaseSave === "function" && window.calls.at(-1)?.args?.payload?.llm_model === "older-model");
        await model.fill("newer-model");
        await page.evaluate(async () => {
            window.releaseSave();
            await new Promise(requestAnimationFrame);
            await new Promise(requestAnimationFrame);
        });
        assert.equal(await model.inputValue(), "newer-model", "An earlier response must not reset the editor while a newer draft awaits debounce");
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "update_settings" && c.args.payload.llm_model === "newer-model"));
        assert.equal(await model.inputValue(), "newer-model", "A save response must not overwrite a newer unsent editor draft");
        await screenshot("ai");

        await data.click();
        await screenshot("data");
        await page.getByRole("button", { name: "备份", exact: true }).click();
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "backup_data"));
        await page.getByRole("button", { name: "还原", exact: true }).click();
        await page.getByRole("alertdialog").waitFor();
        await page.getByRole("button", { name: "取消", exact: true }).click();
        await page.getByRole("button", { name: "清空", exact: true }).click();
        await page.getByRole("alertdialog").waitFor();
        await page.getByRole("button", { name: "取消", exact: true }).click();
        assert.equal(await page.evaluate(() => window.calls.some(c => c.cmd === "clear_history")), false);
        await page.getByRole("button", { name: "清空", exact: true }).click();
        await page.getByRole("button", { name: "确认", exact: true }).click();
        await page.getByRole("alertdialog").waitFor({ state: "detached" });
        await page.waitForFunction(() => window.calls.some(c => c.cmd === "clear_history"));
        await page.getByRole("button", { name: "返回", exact: true }).click();
        await openSettings();
        assert.equal(await data.getAttribute("aria-selected"), "true", "Returning to settings should preserve the selected category");
        await general.focus();
        await page.keyboard.press("ArrowRight");
        await page.waitForFunction(() => document.querySelector("[role='tab'][aria-selected='true']")?.textContent === "剪贴板");
        await page.keyboard.press("End");
        await page.waitForFunction(() => document.querySelector("[role='tab'][aria-selected='true']")?.textContent === "数据");

        // The category bar must not move when the content scrolls in a short window.
        await page.setViewportSize({ width: 320, height: 250 });
        await general.click();
        const tablist = page.getByRole("tablist", { name: "设置分类", exact: true });
        const barTop = (await tablist.boundingBox()).y;
        assert.ok(await panel().evaluate(element => {
            element.scrollTop = element.scrollHeight;
            return element.scrollTop > 0;
        }), "Short windows should scroll only the content");
        assert.equal((await tablist.boundingBox()).y, barTop);
        await clipboard.click();
        assert.equal(await panel().evaluate(element => element.scrollTop), 0);
        await general.click();
        await page.waitForFunction(() => document.querySelector("[role='tabpanel'][data-state='active']")?.scrollTop === 0);
        assert.equal(await panel().evaluate(element => element.scrollTop), 0, "Returning to a category should start at its heading");
        await page.setViewportSize({ width: 320, height: 400 });
        await page.getByRole("button", { name: "切换语言", exact: true }).click();
        for (const name of ["General", "Clipboard", "AI", "Data"]) {
            await page.getByRole("tab", { name, exact: true }).click();
            assert.equal(await panel().count(), 1);
            assert.ok(await panel().evaluate(element => element.scrollWidth <= element.clientWidth), `${name} must fit at 320px`);
            assert.ok(await page.getByRole("tablist").evaluate(element => element.scrollWidth <= element.clientWidth));
            await screenshot(`narrow-${name.toLowerCase()}`);
        }
        await page.getByRole("button", { name: "Toggle theme", exact: true }).click();
        assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
        await screenshot("dark");
        assert.deepEqual(errors, []);
        console.log("Settings: categories, persistence, AI blur-save, data actions, keyboard navigation, fixed tabs, English and narrow layout passed");
    } finally {
        await browser.close();
    }
}
main().catch(error => { console.error(error); process.exitCode = 1; });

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
        const errors = [];
        page.on("pageerror", error => {
            errors.push(error.message);
            console.error(error.message);
        });
        const base = process.env.TEST_URL || "http://127.0.0.1:1421";
        await page.route(`${base}/`, async route => {
            const response = await route.fetch();
            const html = await response.text();
            const boot = `<script type="module">
                import React from '/node_modules/.vite/deps/react.js';
                import ReactDOM from '/node_modules/.vite/deps/react-dom_client.js';
                import { mockIPC } from '/node_modules/@tauri-apps/api/mocks.js';
                import { I18nProvider } from '/src/lib/i18n.tsx';
                import { McpSettings, useMcpSettings } from '/src/components/McpSettings.tsx';
                import '/src/index.css';
                const { createElement } = React;
                const { createRoot } = ReactDOM;
                window.calls = [];
                const keys = ['history','get_stats','create_clip','update_clip','move_clip','pin_clip',
                    'create_group','rename_group','get_clipboard','set_clipboard','get_clipboard_image',
                    'get_clip_image','ocr_image','delete_clip','delete_group','enabled','remember','auto_start'];
                let access = JSON.parse(sessionStorage.getItem('mcp-access') || 'null')
                    || Object.fromEntries(keys.map(key => [key, false]));
                mockIPC(async (cmd, args) => {
                    if (cmd !== 'mcp_action') return null;
                    const action = args.action;
                    window.calls.push(action);
                    if (action.op === 'configure') {
                        if (window.failNextSave) {
                            window.failNextSave = false;
                            throw new Error('Database unavailable');
                        }
                        access = action.access;
                        sessionStorage.setItem('mcp-access', JSON.stringify(access));
                    }
                    return { version: sessionStorage.getItem('mcp-version') || '0.2.0',
                        available: null, present: true, access, config: null };
                }, { shouldMockEvents: true });
                function Harness() { return createElement(McpSettings, { mcp: useMcpSettings() }); }
                createRoot(document.getElementById('root')).render(
                    createElement(I18nProvider, null, createElement(Harness)));
            </script>`;
            await route.fulfill({
                response,
                body: html.replace(/<script type="module" src="\/src\/main\.tsx(?:\?[^"]*)?"><\/script>/, boot),
            });
        });
        await page.goto(base);
        const mode = page.getByRole("combobox", { name: "访问权限" });
        const granted = count => page.getByText(`已授权工具：${count} / 19`, { exact: true }).waitFor();
        const lastAccess = () => page.evaluate(() => window.calls.filter(c => c.op === "configure").at(-1).access);
        await mode.waitFor();
        await granted(0);
        assert.equal(await page.locator("fieldset").count(), 0);
        assert.ok(await page.getByRole("switch", { name: "MCP 服务" }).isDisabled());

        for (const [value, count] of [["0", 10], ["1", 17], ["2", 19]]) {
            await mode.selectOption(value);
            await granted(count);
            assert.equal(await page.locator("fieldset").count(), 0);
            const access = await lastAccess();
            assert.equal("groups" in access, false);
            assert.equal(access.delete_clip, value === "2");
            assert.equal(access.delete_group, value === "2");
        }
        await mode.selectOption("-1");
        assert.equal(await page.locator("fieldset input").count(), 15);
        await page.getByRole("checkbox", { name: "删除单条记录", exact: true }).uncheck();
        await granted(18);
        assert.equal(await mode.inputValue(), "-1");
        await page.getByRole("switch", { name: "MCP 服务" }).click();
        await page.waitForFunction(() => window.calls.filter(c => c.op === "configure").at(-1)?.access.enabled);
        await page.getByRole("checkbox", { name: "记住授权", exact: true }).check();
        await page.getByRole("checkbox", { name: "启动时开启", exact: true }).check();
        await page.waitForFunction(() => window.calls.filter(c => c.op === "configure").at(-1)?.access.auto_start);
        await page.getByRole("checkbox", { name: "记住授权", exact: true }).uncheck();
        await page.waitForFunction(() => !window.calls.filter(c => c.op === "configure").at(-1)?.access.auto_start);
        assert.ok(await page.getByRole("checkbox", { name: "启动时开启", exact: true }).isDisabled());
        await page.reload();
        await granted(18);
        assert.equal(await mode.inputValue(), "-1");

        await page.evaluate(() => { window.failNextSave = true; });
        await mode.selectOption("0");
        await page.getByRole("alert").filter({ hasText: "Database unavailable" }).waitFor();
        await granted(18);
        await page.getByRole("button", { name: "撤销全部授权" }).click();
        await granted(0);
        assert.equal((await lastAccess()).enabled, false);
        assert.equal((await lastAccess()).remember, false);
        assert.equal(await page.locator("fieldset").count(), 0);
        assert.equal(await page.getByText("历史记录授权分组", { exact: true }).count(), 0);

        await mkdir("docs/ui-qa", { recursive: true });
        for (const locale of ["zh-CN", "en"]) {
            for (const width of [320, 400]) {
                await page.evaluate(language => localStorage.setItem("trayclip-locale", language), locale);
                await page.reload();
                await page.getByRole("combobox").waitFor();
                await page.getByRole("combobox").selectOption("2");
                await page.getByRole("combobox").selectOption("-1");
                await page.waitForFunction(() => !document.querySelector("select").disabled);
                await page.setViewportSize({ width, height: 650 });
                const bounds = await page.locator("select").boundingBox();
                assert.ok(bounds.x >= 0 && bounds.x + bounds.width <= width);
                assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
                await page.screenshot({ path: `docs/ui-qa/mcp-${locale}-${width}.png`, fullPage: true });
            }
        }
        await page.evaluate(() => {
            sessionStorage.setItem("mcp-version", "0.1.0");
            sessionStorage.removeItem("mcp-access");
        });
        await page.reload();
        await page.getByRole("combobox").selectOption("1");
        await page.getByText("Granted tools：10 / 10", { exact: true }).waitFor();
        await page.getByRole("combobox").selectOption("-1");
        assert.equal(await page.locator("fieldset input").count(), 6);
        assert.deepEqual(errors, []);
        console.log("PASS: modes 10/17/19, custom, persistence, revoke, rollback, legacy, Chinese/English, 320/400px");
    } finally {
        await browser.close();
    }
}
main().catch(error => { console.error(error); process.exitCode = 1; });

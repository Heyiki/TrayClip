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
        for (const platform of ["Win32", "Linux x86_64", "MacIntel"]) {
            const page = await browser.newPage({ viewport: { width: 400, height: 500 } });
            page.setDefaultTimeout(10_000);
            const errors = [];
            page.on("pageerror", error => errors.push(error.message));
            await page.addInitScript(platform => {
                Object.defineProperty(navigator, "platform", { value: platform });
            }, platform);
            const base = process.env.TEST_URL || "http://127.0.0.1:1421";
            await page.route(`${base}/`, async route => {
                const response = await route.fetch();
                const boot = `<script type="module">
                    import { mockIPC, mockWindows } from '/node_modules/@tauri-apps/api/mocks.js';
                    import { emit } from '/node_modules/@tauri-apps/api/event.js';
                    import { FALLBACK_BOOTSTRAP } from '/src/lib/constants.ts';
                    window.emitTestEvent = emit;
                    window.calls = [];
                    window.behavior = 0;
                    window.failMerge = false;
                    window.holdMerge = false;
                    window.clips = Array.from({ length: 60 }, (_, i) => ({
                        id: 101 + i, content_type: i === 2 ? 'image' : i === 3 ? 'file_paths' : i === 1 ? 'rich_text' : 'plain_text',
                        preview: 'Clip ' + (i + 1), summary: 'Clip ' + (i + 1), preview_truncated: i === 0,
                        has_url: false, image_path: null, file_paths: [], source_app: 'Test',
                        is_pinned: false, is_truncated: false, group_id: null,
                        created_at: new Date().toISOString(), updated_at: new Date().toISOString(), last_used_at: null,
                    }));
                    mockWindows('main');
                    mockIPC((cmd, args) => {
                        window.calls.push({ cmd, args });
                        if (cmd === 'get_config') return { ...FALLBACK_BOOTSTRAP, settings: { ...FALLBACK_BOOTSTRAP.settings, quick_paste: window.behavior } };
                        if (cmd === 'update_settings') { window.behavior = args.payload.quick_paste; return args.payload; }
                        if (cmd === 'list_groups') return [{ id: 1, name: 'Work', created_at: '', updated_at: '' }];
                        if (cmd === 'list_clips') {
                            const filtered = window.clips.filter(c => (!args.payload.keyword || c.summary.includes(args.payload.keyword))
                                && (!args.payload.content_types || args.payload.content_types.includes(c.content_type)));
                            const start = (args.payload.page - 1) * args.payload.page_size;
                            return { items: filtered.slice(start, start + args.payload.page_size), total: filtered.length,
                                has_more: start + args.payload.page_size < filtered.length };
                        }
                        if (cmd === 'recopy_clips_text') {
                            if (window.failMerge) throw new Error('Clip no longer exists');
                            if (window.holdMerge) return new Promise(resolve => { window.finishMerge = resolve; });
                        }
                        if (cmd === 'plugin:app|version') return '0.3.4';
                        return null;
                    }, { shouldMockEvents: true });
                    await import('/src/main.tsx');
                </script>`;
                await route.fulfill({
                    response,
                    body: (await response.text()).replace(/<script type="module" src="\/src\/main\.tsx(?:\?[^"]*)?"><\/script>/, boot),
                });
            });
            await page.goto(base);
            await page.waitForFunction(() => document.activeElement?.matches("[data-clip-list]"));
            const primary = platform === "MacIntel" ? "Meta" : "Control";
            const row = id => page.locator(`[data-clip-card][data-clip-id="${id}"]`);
            // Click the content, not a row action.
            const select = (id, modifiers = []) => row(id).getByText(`Clip ${id - 100}`, { exact: true }).click({ modifiers });
            const selected = () => page.locator("[data-clip-card][data-merge-selected]").evaluateAll(els => els.map(el => Number(el.dataset.clipId)));
            const merges = () => page.evaluate(() => window.calls.filter(c => c.cmd === "recopy_clips_text").map(c => c.args.clipIds));
            const hides = () => page.evaluate(() => window.calls.filter(c => c.cmd === "hide_window"));
            const copyButton = () => page.getByRole("button", { name: "合并复制", exact: true });
            const cancel = () => page.getByRole("button", { name: "取消多选", exact: true }).click();
            const wake = async () => {
                await page.evaluate(() => window.emitTestEvent("focus-main-list"));
                await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));
            };

            const initialListBox = await page.locator("[data-clip-list]").boundingBox();
            const initialRowBox = await row(101).boundingBox();
            await select(102, [primary]);
            await select(101, [primary]);
            assert.deepEqual(await selected(), [101, 102]);
            assert.deepEqual(await page.locator("[data-clip-list]").boundingBox(), initialListBox,
                "Showing the floating toolbar must not resize or move the list");
            assert.equal((await row(101).boundingBox()).y, initialRowBox.y,
                "Showing the toolbar must not shift the first card");
            assert.equal(await page.evaluate(() => window.calls.some(c => c.cmd === "recopy_clip")), false);
            await copyButton().click();
            await page.waitForFunction(() => window.calls.some(c => c.cmd === "recopy_clips_text"));
            assert.deepEqual(await merges(), [[101, 102]], "Merge order follows the list, not click order");
            await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));

            await select(101, [primary]);
            await select(102, [primary]);
            await select(101, [primary]);
            assert.deepEqual(await selected(), [102], "Modifier-click toggles an individual record off");
            assert.equal(await row(101).getAttribute("data-selected"), null, "Deselected records must not look selected");
            await page.getByRole("button", { name: "取消多选", exact: true }).focus();
            await page.keyboard.press("Enter");
            assert.deepEqual(await selected(), [], "Enter on cancel must not execute a merge");
            assert.equal((await merges()).length, 1);

            await row(101).getByText("Clip 1", { exact: true }).dblclick({ modifiers: ["Shift"] });
            assert.equal(await page.evaluate(() => window.calls.some(c => c.cmd === "recopy_clip")), false);
            await cancel();
            await select(101);
            await select(105, ["Shift"]);
            assert.deepEqual(await selected(), [101, 102, 105], "Ranges skip image and file records");
            await select(103, [primary]);
            assert.deepEqual(await selected(), [101, 102, 105]);
            const beforeEscape = await hides();
            await page.keyboard.press("Escape");
            assert.deepEqual(await selected(), []);
            assert.deepEqual(await hides(), beforeEscape, "First Escape only cancels selection");

            await select(101);
            await page.keyboard.press("Shift+ArrowDown");
            assert.deepEqual(await selected(), [101, 102]);
            await page.keyboard.press("Shift+ArrowDown");
            assert.deepEqual(await selected(), [101, 102, 105]);
            await page.keyboard.press("Shift+ArrowUp");
            assert.deepEqual(await selected(), [101, 102]);
            await page.keyboard.press("ArrowDown");
            assert.deepEqual(await selected(), [], "Ordinary arrows return to single-row navigation");

            // Selection survives reordering, but not deletion or a query change.
            await select(101, [primary]);
            await select(102, [primary]);
            await page.evaluate(() => {
                window.clips = [window.clips[1], window.clips[0], ...window.clips.slice(2)];
                return window.emitTestEvent("clips://updated");
            });
            await page.waitForFunction(() => document.querySelector("[data-clip-card]")?.dataset.clipId === "102");
            assert.deepEqual(await selected(), [102, 101]);
            await page.keyboard.press("Enter");
            await page.waitForFunction(() => window.calls.filter(c => c.cmd === "recopy_clips_text").length === 2);
            assert.deepEqual((await merges())[1], [102, 101]);
            await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));
            await select(101, [primary]);
            await select(102, [primary]);
            await page.evaluate(() => {
                window.clips = window.clips.filter(c => c.id !== 101);
                return window.emitTestEvent("clips://updated");
            });
            await row(101).waitFor({ state: "detached" });
            assert.deepEqual(await selected(), [102]);
            const search = page.locator("[data-clip-search]");
            await search.fill("Clip 2");
            await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));
            await search.fill("");
            await row(105).waitFor();

            await select(102, [primary]);
            await select(105, [primary]);
            await page.getByRole("button", { name: "Work", exact: true }).click();
            await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));
            await page.getByRole("button", { name: "全部", exact: true }).click();
            await select(102, [primary]);
            await select(105, [primary]);
            await page.getByRole("button", { name: "筛选类型", exact: true }).click();
            await page.getByRole("menuitemradio", { name: "文本", exact: true }).click();
            await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));
            await page.getByRole("button", { name: "清除类型筛选", exact: true }).click();
            await row(103).waitFor();

            // Failed writes retain selection and must not hide the window.
            await select(102, [primary]);
            await select(105, [primary]);
            await page.evaluate(() => { window.failMerge = true; });
            const beforeFailure = await hides();
            await page.keyboard.press("Enter");
            await page.getByText("合并复制失败，请重试。", { exact: true }).waitFor();
            assert.deepEqual(await selected(), [102, 105]);
            assert.deepEqual(await hides(), beforeFailure);
            await page.evaluate(() => { window.failMerge = false; window.holdMerge = true; });
            const beforeBusy = (await merges()).length;
            await page.keyboard.press("Enter");
            await page.waitForFunction(() => typeof window.finishMerge === "function");
            await page.keyboard.press("Enter");
            await page.keyboard.press("Enter");
            assert.equal((await merges()).length, beforeBusy + 1);
            assert.equal(await copyButton().isDisabled(), true);
            await page.evaluate(() => { window.holdMerge = false; window.finishMerge(); });
            await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));

            // Menus and modal dialogs retain ownership of Enter and selection keys.
            await select(102, [primary]);
            await select(105, [primary]);
            await row(102).click({ button: "right" });
            await page.getByRole("menu").waitFor();
            const beforeMenu = (await merges()).length;
            await page.keyboard.press("Shift+ArrowDown");
            assert.equal((await merges()).length, beforeMenu);
            await page.keyboard.press("Escape");
            await page.getByRole("menu").waitFor({ state: "detached" });
            await row(102).hover();
            await row(102).getByRole("button", { name: "删除", exact: true }).click();
            await page.getByRole("alertdialog").waitFor();
            await page.keyboard.press("Shift+ArrowDown");
            assert.equal((await merges()).length, beforeMenu);
            await page.keyboard.press("Escape");
            await page.getByRole("alertdialog").waitFor({ state: "detached" });
            await cancel();

            // Native controls must remain single-item actions; modifier-click may not copy.
            await row(102).hover();
            const beforeSingle = await page.evaluate(() => window.calls.filter(c => c.cmd === "recopy_clip").length);
            await row(102).getByRole("button", { name: "复制", exact: true }).click({ modifiers: [primary] });
            assert.equal(await page.evaluate(() => window.calls.filter(c => c.cmd === "recopy_clip").length), beforeSingle);
            await cancel();
            await row(102).hover();
            await row(102).getByRole("button", { name: "复制", exact: true }).click();
            await page.waitForFunction(n => window.calls.filter(c => c.cmd === "recopy_clip").length === n + 1, beforeSingle);

            await select(102, [primary]);
            await select(105, [primary]);
            const beforeControlEnter = (await merges()).length;
            await row(102).hover();
            await row(102).getByRole("button", { name: "复制", exact: true }).focus();
            await page.keyboard.press("Enter");
            await page.waitForFunction(n => window.calls.filter(c => c.cmd === "recopy_clip").length === n + 2, beforeSingle);
            assert.equal((await merges()).length, beforeControlEnter);
            await cancel();

            // An appended page must keep IDs selected in earlier virtual rows.
            await wake();
            await select(102, [primary]);
            await page.locator("[data-clip-list]").evaluate(el => { el.scrollTop = el.scrollHeight; });
            await page.waitForFunction(() => window.calls.some(c => c.cmd === "list_clips" && c.args.payload.page === 2));
            await page.locator("[data-clip-list]").evaluate(el => { el.scrollTop = el.scrollHeight; });
            await row(160).waitFor();
            await select(160, [primary]);
            await page.locator("[data-clip-list]").evaluate(el => { el.scrollTop = el.scrollHeight; });
            await page.waitForFunction(() => {
                const last = document.querySelector('[data-clip-card][data-clip-id="160"]')?.getBoundingClientRect();
                const toolbar = document.querySelector("[data-merge-toolbar]")?.getBoundingClientRect();
                return last && toolbar && last.bottom <= toolbar.top;
            });
            await copyButton().click();
            await page.waitForFunction(() => window.calls.some(c => c.cmd === "recopy_clips_text" && c.args.clipIds.includes(160)));
            assert.deepEqual((await merges()).at(-1), [102, 160]);
            await wake();
            await row(102).waitFor();

            // Both post-copy settings use the same path as ordinary copies.
            for (const behavior of platform === "Win32" ? [1, 2] : [2]) {
                await page.getByRole("button", { name: "设置", exact: true }).click();
                await page.getByRole("menuitem", { name: "设置", exact: true }).click();
                await page.getByRole("tab", { name: "剪贴板", exact: true }).click();
                await page.locator("#settings-copy").click();
                await page.getByRole("option", { name: behavior === 1 ? "快捷粘贴" : "隐藏窗口", exact: true }).click();
                await page.getByRole("button", { name: "返回", exact: true }).click();
                await select(102, [primary]);
                await select(105, [primary]);
                const before = (await hides()).length;
                await page.keyboard.press("Enter");
                await page.waitForFunction(n => window.calls.filter(c => c.cmd === "hide_window").length > n, before);
                assert.equal((await hides()).at(-1).args.pasteAfter, behavior === 1);
                await page.waitForFunction(() => !document.querySelector("[data-merge-selected]"));
            }

            await select(102, [primary]);
            await select(105, [primary]);
            assert.deepEqual(await selected(), [102, 105]);
            for (const width of [400, 320]) {
                await page.setViewportSize({ width, height: 500 });
                assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
                const toolbar = page.locator("[data-merge-toolbar]");
                const box = await toolbar.boundingBox();
                assert.ok(box && box.x >= 0 && box.x + box.width <= width);
                assert.ok(Math.abs(box.x + box.width / 2 - width / 2) <= 1, "Toolbar should be centered");
                assert.ok(Math.abs(500 - box.y - box.height - 12) <= 1, "Toolbar should float 12px above the bottom");
                for (const theme of ["light", "dark"]) {
                    await page.evaluate(theme => { document.documentElement.dataset.theme = theme; }, theme);
                    assert.equal(await copyButton().getAttribute("data-variant"), "default",
                        "Merged copy should remain the visually primary action");
                    assert.equal(await toolbar.evaluate(el => {
                        const card = document.querySelector("[data-clip-card]");
                        const copy = el.querySelector("button");
                        return getComputedStyle(copy).backgroundColor !== getComputedStyle(el).backgroundColor
                            && (document.documentElement.dataset.theme !== "dark"
                                || getComputedStyle(el).backgroundColor !== getComputedStyle(card).backgroundColor);
                    }), true, "The primary action and dark floating surface must stand out");
                    if (process.env.UI_SCREENSHOT) {
                        await page.screenshot({
                            path: process.env.UI_SCREENSHOT.replace(/(\.[^.]+)$/, `-${platform.split(" ")[0]}-${width}-${theme}$1`),
                            animations: "disabled",
                        });
                    }
                }
            }
            assert.deepEqual(errors, []);
            console.log(`${platform}: selection, ordering, paging, reset, failures, isolation and post-copy behavior passed`);
            await page.close();
        }
    } finally {
        await browser.close();
    }
}

main().catch(error => { console.error(error); process.exitCode = 1; });

const assert = require("node:assert/strict");
const { readFileSync } = require("node:fs");
const { test } = require("node:test");
const { join } = require("node:path");
const { runInNewContext } = require("node:vm");
const ts = require("typescript");

test("desktop platform detection shares a user-agent fallback when platform is empty", () => {
    const source = readFileSync(join(__dirname, "../src/lib/platform.ts"), "utf8");
    const compiled = ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.CommonJS } }).outputText;
    for (const [navigator, expected] of [
        [{ platform: "Win32", userAgent: "Macintosh" }, "windows"],
        [{ platform: "MacIntel", userAgent: "" }, "macos"],
        [{ platform: "Linux x86_64", userAgent: "" }, "linux"],
        [{ platform: "", userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)" }, "windows"],
        [{ platform: "", userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X)" }, "macos"],
        [{ platform: "iPad", userAgent: "" }, "macos"],
        [undefined, "linux"],
    ]) {
        const context = { exports: {}, ...(navigator ? { navigator } : {}) };
        runInNewContext(compiled, context);
        assert.equal(context.exports.platform, expected);
        assert.equal(context.exports.isMac, expected === "macos");
        assert.equal(context.exports.isWindows, expected === "windows");
    }
});

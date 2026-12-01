import type { SourceApp } from "./types";

export function sameSourceApp(left: SourceApp, right: SourceApp): boolean {
    const id = (app: SourceApp) => app.platform === "windows"
        ? app.identifier.trim().replace(/\//g, "\\").toLowerCase()
        : app.identifier.trim();
    return left.platform === right.platform && id(left) === id(right);
}

export function manualSourceApp(platform: SourceApp["platform"], value: string): SourceApp | null {
    const identifier = value.trim();
    const valid = platform === "windows"
        ? /^(?:[a-z]:[/\\]|\\\\)/i.test(identifier)
        : platform === "macos"
            ? /^[a-z0-9-]+(?:\.[a-z0-9-]+)+$/i.test(identifier)
            : identifier.startsWith("/");
    if (!valid || /[\0\r\n]/.test(identifier) || identifier.length > 32768) return null;
    const name = (platform === "macos" ? identifier : identifier.split(/[/\\]/).pop()) || identifier;
    return { platform, identifier, name: name.slice(0, 256) };
}

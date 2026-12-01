import type { SourceApp } from "@/lib/types";

const platformHint = typeof navigator === "undefined" ? "" : navigator.platform || navigator.userAgent;

export const platform: SourceApp["platform"] = /Win/.test(platformHint) ? "windows"
    : /Mac|iPhone|iPad/.test(platformHint) ? "macos" : "linux";
export const isMac = platform === "macos";
export const isWindows = platform === "windows";

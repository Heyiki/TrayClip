import { useCallback, useRef, useState } from "react";
import { getConfig, updateCaptureExclusions, updateHotkey, updateSettings } from "@/lib/api";
import { FALLBACK_BOOTSTRAP } from "@/lib/constants";
import type { AppSettings, ConfigPayload, HotkeyActionKey, SourceApp } from "@/lib/types";

export function useSettings() {
    const [config, setConfig] = useState<ConfigPayload>(() => ({
        settings: FALLBACK_BOOTSTRAP.settings,
        hotkeys: FALLBACK_BOOTSTRAP.hotkeys,
    }));
    const settingsRef = useRef(config.settings);
    const [saveError, setSaveError] = useState<false | true | "hotkey">(false);
    const pending = useRef<Promise<unknown>>(Promise.resolve());

    // Build each patch against the last confirmed response, not an older rendered form.
    const enqueue = useCallback(<T,>(operation: () => Promise<T>): Promise<T> => {
        const request = pending.current.then(operation);
        pending.current = request.catch(() => {});
        return request;
    }, []);

    const applySettings = useCallback((settings: AppSettings) => {
        settingsRef.current = settings;
        setConfig(current => ({ ...current, settings }));
    }, []);

    const loadConfig = useCallback(() => enqueue(async () => {
        const next = await getConfig();
        settingsRef.current = next.settings;
        setConfig({ settings: next.settings, hotkeys: next.hotkeys });
    }), [enqueue]);

    const saveSettings = useCallback(async (patch: Partial<AppSettings>) => {
        try {
            await enqueue(async () => {
                applySettings(await updateSettings({ ...settingsRef.current, ...patch }));
                setSaveError(false);
            });
        } catch {
            setSaveError(true);
        }
    }, [applySettings, enqueue]);

    const saveExclusions = useCallback((apps: SourceApp[]) => enqueue(async () => {
        applySettings(await updateCaptureExclusions(apps));
    }), [applySettings, enqueue]);

    const saveHotkey = useCallback(async (actionKey: HotkeyActionKey, hotkeyValue: string) => {
        try {
            await enqueue(async () => {
                const updated = await updateHotkey(actionKey, hotkeyValue);
                setConfig(current => ({
                    ...current,
                    hotkeys: current.hotkeys.some(hotkey => hotkey.action_key === updated.action_key)
                        ? current.hotkeys.map(hotkey => hotkey.action_key === updated.action_key ? updated : hotkey)
                        : [...current.hotkeys, updated],
                }));
                setSaveError(false);
            });
        } catch {
            setSaveError("hotkey");
        }
    }, [enqueue]);

    const dismissSaveError = useCallback(() => setSaveError(false), []);
    return { config, settingsRef, loadConfig, saveSettings, saveExclusions, saveHotkey, saveError, dismissSaveError };
}

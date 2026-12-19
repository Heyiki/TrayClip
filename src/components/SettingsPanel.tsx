import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Tabs } from "radix-ui";
import { ArrowLeft, RotateCcw } from "lucide-react";
import type { AppSettings, HotkeyActionKey, HotkeySetting, QuickPasteBehavior, SourceApp } from "@/lib/types";
import { CaptureExclusions } from "@/components/CaptureExclusions";
import { useTranslation, type Locale } from "@/lib/i18n";
import { Switch } from "@/components/ui/switch";
import { Input } from "@/components/ui/input";
import { DebouncedInput } from "@/components/DebouncedInput";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Button } from "@/components/ui/button";
import { HotkeyRecorder, DEFAULT_HOTKEYS } from "@/components/HotkeyRecorder";
import { isWindows } from "@/lib/platform";
import { TransferSettings } from "./TransferPanel";
import { OcrSettings } from "./OcrSettings";
import { PluginUpdates } from "./PluginUpdates";
import { McpSettings } from "./McpSettings";
import type { useOcrPlugin } from "@/hooks/useOcrPlugin";
import type { Transfer } from "@/hooks/useTransfer";

export type SettingsCategory = "general" | "clipboard" | "ai" | "plugins" | "data";

interface SettingsPanelProps {
  transfer?: Transfer;
  ocr: ReturnType<typeof useOcrPlugin>;
  settings: AppSettings;
  hotkeys: HotkeySetting[];
  category: SettingsCategory;
  onCategoryChange: (category: SettingsCategory) => void;
  onBack: () => void;
  onSettingsChange: (patch: Partial<AppSettings>) => void;
  onExclusionsChange: (apps: SourceApp[]) => Promise<void>;
  onHotkeyChange: (actionKey: HotkeyActionKey, hotkeyValue: string) => void;
  onBackup: () => void;
  onRestore: () => void;
  onClearHistory: () => void;
}

const rowClass = "flex min-h-11 items-center justify-between gap-3 border-b border-border/40 py-1.5";
const labelClass = "min-w-0 flex-1 text-[13px] leading-5 text-foreground/80";
const headingClass = "mb-1 mt-4 text-[11px] font-medium text-muted-foreground first:mt-0";
const panelClass = "min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 py-3 outline-none";
const selectClass = "w-[min(164px,48%)] shrink-0 text-xs";

export function SettingsPanel({
                                transfer,
                                ocr,
                                settings,
                                hotkeys,
                                category,
                                onCategoryChange,
                                onBack,
                                onSettingsChange,
                                onExclusionsChange,
                                onHotkeyChange,
                                onBackup,
                                onRestore,
                                onClearHistory,
                              }: SettingsPanelProps) {
  const { t, locale, setLocale } = useTranslation();
  const hotkeyMap = useMemo(() => new Map(hotkeys.map((h) => [h.action_key, h.hotkey_value])), [hotkeys]);
  const [retentionDraft, setRetentionDraft] = useState(() => String(settings.retention_limit));
  const rootRef = useRef<HTMLDivElement>(null);
  const quickPasteBehavior = isWindows
      ? settings.quick_paste
      : settings.quick_paste === 1 ? 2 : settings.quick_paste;

  useEffect(() => {
    setRetentionDraft(String(settings.retention_limit));
  }, [settings.retention_limit]);

  useLayoutEffect(() => {
    const frame = window.requestAnimationFrame(() => {
      rootRef.current?.querySelector<HTMLElement>("[role='tabpanel'][data-state='active']")?.scrollTo(0, 0);
    });
    return () => window.cancelAnimationFrame(frame);
  }, [category]);

  const retentionValue = Math.max(5, Math.min(10000, Number(retentionDraft) || 5));
  const retentionDirty = retentionValue !== settings.retention_limit;

  const applyRetentionLimit = () => {
    if (!retentionDirty) {
      setRetentionDraft(String(settings.retention_limit));
      return;
    }
    onSettingsChange({ retention_limit: retentionValue });
  };

  return (
      <Tabs.Root ref={rootRef} value={category} onValueChange={value => {
        // Tabs switch on mouse-down, before the editor's normal blur can flush its draft.
        if (document.activeElement instanceof HTMLInputElement) document.activeElement.blur();
        onCategoryChange(value as SettingsCategory);
      }}
                 className="flex min-h-0 flex-1 flex-col bg-muted">
        <div className="flex shrink-0 items-center gap-1 px-3 pb-1 pt-2">
          <Button variant="ghost" size="icon" className="size-7" title={t.back} aria-label={t.back} onClick={onBack}>
            <ArrowLeft className="size-4" />
          </Button>
          <h2 className="text-sm font-semibold">{t.settings}</h2>
        </div>
        <Tabs.List aria-label={t.settingsCategories} className="mx-4 flex shrink-0 justify-between border-b border-border/60">
          {([
            ["general", t.settingsGeneral],
            ["clipboard", t.settingsClipboard],
            ["ai", "AI"],
            ["plugins", t.settingsPlugins],
            ["data", t.settingsData],
          ] as const).map(([value, label]) => (
              <Tabs.Trigger key={value} value={value}
                            className="h-9 grow border-b-2 border-transparent px-1 text-xs text-muted-foreground outline-none hover:bg-foreground/[0.04] focus-visible:bg-foreground/[0.06] data-[state=active]:border-primary data-[state=active]:font-medium data-[state=active]:text-primary">
                {label}
              </Tabs.Trigger>
          ))}
        </Tabs.List>

        <Tabs.Content value="general" className={panelClass}>
          <h3 className={headingClass}>{t.settingsStartupWindow}</h3>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-startup">{t.launchOnStartup}</label>
            <Switch id="settings-startup" checked={settings.launch_on_startup}
                    onCheckedChange={checked => onSettingsChange({ launch_on_startup: checked })} />
          </div>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-close">{t.closeBehavior}</label>
            <Select value={settings.close_behavior}
                    onValueChange={value => onSettingsChange({ close_behavior: value as "hide" | "exit" | "ask" })}>
              <SelectTrigger id="settings-close" className={selectClass}><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="hide" className="text-xs">{t.hideToTrayRecommended}</SelectItem>
                <SelectItem value="exit" className="text-xs">{t.exitDirectly}</SelectItem>
                <SelectItem value="ask" className="text-xs">{t.askEveryTime}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-position">{t.panelPosition}</label>
            <Select value={settings.panel_position}
                    onValueChange={value => onSettingsChange({ panel_position: value as "center" | "follow_mouse" })}>
              <SelectTrigger id="settings-position" className={selectClass}><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="center" className="text-xs">{t.centerScreen}</SelectItem>
                <SelectItem value="follow_mouse" className="text-xs">{t.followMouse}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <h3 className={headingClass}>{t.settingsPreferences}</h3>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-locale">{t.settingsLanguage}</label>
            <Select value={locale} onValueChange={value => setLocale(value as Locale)}>
              <SelectTrigger id="settings-locale" className={selectClass}><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="zh-CN" className="text-xs">简体中文</SelectItem>
                <SelectItem value="en" className="text-xs">English</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <h3 className={headingClass}>{t.hotkeys}</h3>
          <div className={rowClass}>
            <span className={labelClass}>{t.openMainWindow}</span>
            <div className="flex shrink-0 items-center gap-1">
              <HotkeyRecorder actionKey="open_main_window"
                              currentValue={hotkeyMap.get("open_main_window") ?? DEFAULT_HOTKEYS.open_main_window}
                              onSave={onHotkeyChange} />
              <Button variant="ghost" size="icon" className="size-7 shrink-0 text-muted-foreground"
                      title={t.restoreDefault} aria-label={t.restoreDefault}
                      onClick={() => onHotkeyChange("open_main_window", DEFAULT_HOTKEYS.open_main_window)}>
                <RotateCcw className="size-3.5" />
              </Button>
            </div>
          </div>
          {isWindows && (
              <div className={rowClass}>
                <label className={labelClass} htmlFor="settings-win-v">{t.interceptWinV}</label>
                <Switch id="settings-win-v" checked={settings.intercept_win_v}
                        onCheckedChange={checked => onSettingsChange({ intercept_win_v: checked })} />
              </div>
          )}
        </Tabs.Content>

        <Tabs.Content value="clipboard" className={panelClass}>
          <h3 className={headingClass}>{t.settingsHistoryCapture}</h3>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-retention">{t.retentionLimit}</label>
            <div className="flex shrink-0 items-center gap-1.5">
              <Input id="settings-retention" type="number" className="w-[72px] text-right text-xs"
                     min={5} max={10000} value={retentionDraft} onChange={event => setRetentionDraft(event.target.value)}
                     onKeyDown={event => {
                       if (event.key === "Enter") applyRetentionLimit();
                       else if (event.key === "Escape") setRetentionDraft(String(settings.retention_limit));
                     }} />
              <Button variant="outline" size="sm" className="px-2 text-[11px]" disabled={!retentionDirty}
                      onClick={applyRetentionLimit}>{t.apply}</Button>
            </div>
          </div>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-pause">{t.pauseCapture}</label>
            <Switch id="settings-pause" checked={settings.pause_capture}
                    onCheckedChange={checked => onSettingsChange({ pause_capture: checked })} />
          </div>
          <div className="border-b border-border/40">
            <CaptureExclusions apps={settings.excluded_apps} onChange={onExclusionsChange} />
          </div>
          <h3 className={headingClass}>{t.settingsCopyHints}</h3>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-copy">{t.copyAfterBehavior}</label>
            <Select value={String(quickPasteBehavior)}
                    onValueChange={value => onSettingsChange({ quick_paste: Number(value) as QuickPasteBehavior })}>
              <SelectTrigger id="settings-copy" className={selectClass}><SelectValue /></SelectTrigger>
              <SelectContent>
                <SelectItem value="0" className="text-xs">{t.copyAfterNone}</SelectItem>
                {isWindows ? <SelectItem value="1" className="text-xs">{t.copyAfterQuickPaste}</SelectItem> : null}
                <SelectItem value="2" className="text-xs">{t.copyAfterHideWindow}</SelectItem>
              </SelectContent>
            </Select>
          </div>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-url-toast">{t.urlToast}</label>
            <Switch id="settings-url-toast" checked={settings.url_toast}
                    onCheckedChange={checked => onSettingsChange({ url_toast: checked })} />
          </div>
        </Tabs.Content>

        <Tabs.Content value="ai" className={panelClass}>
          <h3 className={headingClass}>{t.aiEnhancement}</h3>
          <div className={rowClass}>
            <label className={labelClass} htmlFor="settings-ai">{t.enableAi}</label>
            <Switch id="settings-ai" checked={settings.llm_enabled}
                    onCheckedChange={checked => onSettingsChange({ llm_enabled: checked })} />
          </div>
          <div className={settings.llm_enabled ? "" : "opacity-50"}>
            <div className="mt-3 space-y-1.5">
              <label htmlFor="settings-api-url" className="text-xs text-muted-foreground">{t.llmApiUrl}</label>
              <DebouncedInput id="settings-api-url" className="w-full text-xs" placeholder="https://api.openai.com/v1"
                              title={t.llmApiUrlHint} disabled={!settings.llm_enabled} value={settings.llm_api_url}
                              onChange={value => onSettingsChange({ llm_api_url: value })} />
            </div>
            <div className="mt-3 space-y-1.5">
              <label htmlFor="settings-api-key" className="text-xs text-muted-foreground">{t.llmApiKey}</label>
              <DebouncedInput id="settings-api-key" type="password" className="w-full text-xs" placeholder="sk-..."
                              disabled={!settings.llm_enabled} value={settings.llm_api_key}
                              onChange={value => onSettingsChange({ llm_api_key: value })} />
            </div>
            <div className="mt-3 space-y-1.5">
              <label htmlFor="settings-model" className="text-xs text-muted-foreground">{t.llmModel}</label>
              <DebouncedInput id="settings-model" className="w-full text-xs" placeholder="gpt-4o-mini"
                              disabled={!settings.llm_enabled} value={settings.llm_model}
                              onChange={value => onSettingsChange({ llm_model: value })} />
            </div>
            <div className={`${rowClass} mt-3`}>
              <label className={labelClass} htmlFor="settings-ai-translate">{t.aiTranslate}</label>
              <Switch id="settings-ai-translate" disabled={!settings.llm_enabled} checked={settings.llm_ai_translate}
                      onCheckedChange={checked => onSettingsChange({ llm_ai_translate: checked })} />
            </div>
          </div>
        </Tabs.Content>

        <Tabs.Content value="plugins" className={panelClass}>
          <PluginUpdates ocr={ocr} transfer={transfer} />
          <OcrSettings ocr={ocr} />
          {transfer && <TransferSettings transfer={transfer} />}
          <McpSettings />
        </Tabs.Content>

        <Tabs.Content value="data" className={panelClass}>
          <h3 className={headingClass}>{t.settingsBackupRestore}</h3>
          <div className={rowClass}>
            <span className={labelClass}>{t.backupData}</span>
            <Button variant="outline" size="sm" className="shrink-0 text-xs" onClick={onBackup}>{t.backup}</Button>
          </div>
          <div className={rowClass}>
            <span className={labelClass}>{t.settingsRestoreData}</span>
            <Button variant="outline" size="sm" className="shrink-0 text-xs" onClick={onRestore}>{t.restore}</Button>
          </div>
          <h3 className={headingClass}>{t.settingsHistoryCleanup}</h3>
          <div className={rowClass}>
            <span className="min-w-0 flex-1 text-[13px] text-destructive">{t.clearHistory}</span>
            <Button variant="destructive" size="sm" className="shrink-0 text-xs" onClick={onClearHistory}>{t.clear}</Button>
          </div>
        </Tabs.Content>
      </Tabs.Root>
  );
}

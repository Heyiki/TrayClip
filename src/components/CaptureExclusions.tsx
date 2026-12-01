import { useState } from "react";
import { FolderOpen, Plus, X } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import type { SourceApp } from "@/lib/types";
import { useTranslation } from "@/lib/i18n";
import { manualSourceApp, sameSourceApp } from "@/lib/capture-exclusions";
import { platform } from "@/lib/platform";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Dialog, DialogContent, DialogDescription, DialogTitle, DialogTrigger } from "@/components/ui/dialog";

export function CaptureExclusions({ apps, onChange }: {
    apps: SourceApp[];
    onChange: (apps: SourceApp[]) => Promise<void>;
}) {
    const { t } = useTranslation();
    const [identifier, setIdentifier] = useState("");
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState<string | null>(null);
    const [isOpen, setIsOpen] = useState(false);

    const save = async (next: SourceApp[], clearInput = false) => {
        setBusy(true);
        setError(null);
        try {
            await onChange(next);
            if (clearInput) setIdentifier("");
        } catch {
            setError(t.exclusionsSaveFailed);
        } finally {
            setBusy(false);
        }
    };
    const add = () => {
        if (busy) return;
        const app = manualSourceApp(platform, identifier);
        if (!app) { setError(t.invalidAppIdentifier); return; }
        if (apps.some(existing => sameSourceApp(existing, app))) {
            setError(t.duplicateExcludedApp);
            return;
        }
        void save([...apps, app], true);
    };
    const choose = async () => {
        try {
            const path = await open({ multiple: false, directory: false,
                ...(platform === "windows" ? { filters: [{ name: "Application", extensions: ["exe"] }] } : {}),
            });
            if (typeof path === "string") { setIdentifier(path); setError(null); }
        } catch { setError(t.invalidAppIdentifier); }
    };

    return (
        <section className="min-w-0 py-2" aria-label={t.captureExclusions}>
            <Dialog open={isOpen} onOpenChange={next => {
                setIsOpen(next);
                if (!next) { setIdentifier(""); setError(null); }
            }}>
                <div className="flex min-w-0 items-center gap-2">
                    <h4 className="flex-1 text-[13px] text-foreground/80">{t.captureExclusions}</h4>
                    <span className="text-xs text-muted-foreground">{t.excludedAppsCount(apps.length)}</span>
                    <DialogTrigger asChild>
                        <Button variant="ghost" size="icon" className="size-7 shrink-0"
                                title={t.addExcludedApp} aria-label={t.addExcludedApp}>
                            <Plus className="size-3.5" />
                        </Button>
                    </DialogTrigger>
                </div>
                <DialogContent className="flex max-h-[calc(100dvh-2rem)] flex-col gap-3 overflow-hidden">
                    <DialogTitle className="shrink-0 pr-6">{t.captureExclusions}</DialogTitle>
                    <DialogDescription className="shrink-0 text-[11px] leading-4">{t.captureExclusionsNote}</DialogDescription>
                    {platform !== "windows" ? <p className="shrink-0 text-[11px] leading-4 text-muted-foreground">{t.captureExclusionsApproximate}</p> : null}
                    <div className="min-h-0 overflow-y-auto overscroll-contain divide-y divide-border/50">
                        {apps.length === 0 ? <p className="py-1 text-xs text-muted-foreground">{t.noExcludedApps}</p> : apps.map((app, index) => (
                            <div key={`${app.platform}:${app.identifier}`} data-excluded-app className="flex min-w-0 items-center gap-2 py-1.5">
                                <div className="min-w-0 flex-1">
                                    <div className="truncate text-xs" title={app.name}>{app.name}</div>
                                    <div className="truncate text-[10px] text-muted-foreground" title={app.identifier}>{app.platform}: {app.identifier}</div>
                                </div>
                                <Button variant="ghost" size="icon" className="size-7 shrink-0" disabled={busy}
                                        title={t.removeExcludedApp(app.name)} aria-label={t.removeExcludedApp(app.name)}
                                        onClick={() => void save(apps.filter((_, i) => i !== index))}>
                                    <X className="size-3.5" />
                                </Button>
                            </div>
                        ))}
                    </div>
                    <div className="flex min-w-0 shrink-0 items-center gap-1.5">
                        <Input aria-label={t.appIdentifier} className="min-w-0 flex-1 text-xs" value={identifier}
                               placeholder={platform === "macos" ? "com.example.app" : platform === "windows" ? "C:\\Apps\\App.exe" : "/usr/bin/app"}
                               disabled={busy} onChange={event => setIdentifier(event.target.value)}
                               onKeyDown={event => {
                                   if (event.key === "Enter" && !event.nativeEvent.isComposing) { event.preventDefault(); add(); }
                               }} />
                        {platform !== "macos" ? <Button variant="outline" size="icon" className="size-8 shrink-0"
                                                        title={t.chooseApplication} aria-label={t.chooseApplication} disabled={busy} onClick={() => void choose()}>
                            <FolderOpen className="size-3.5" />
                        </Button> : null}
                        <Button variant="outline" size="icon" className="size-8 shrink-0" disabled={busy || !identifier.trim() || apps.length >= 100}
                                title={t.addExcludedApp} aria-label={t.addExcludedApp} onClick={add}>
                            <Plus className="size-3.5" />
                        </Button>
                    </div>
                    {busy ? <p role="status" className="shrink-0 text-xs text-muted-foreground">{t.exclusionsSaving}</p> : null}
                    {error ? <p role="alert" className="shrink-0 text-xs text-destructive">{error}</p> : null}
                </DialogContent>
            </Dialog>
        </section>
    );
}

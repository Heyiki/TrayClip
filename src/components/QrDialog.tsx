import { useCallback, useEffect, useRef, useState } from "react";
import { Check, Copy, ExternalLink, LoaderCircle } from "lucide-react";
import { openUrl } from "@tauri-apps/plugin-opener";
import { recognizeQrCodes } from "@/lib/api";
import { useTranslation } from "@/lib/i18n";
import { Button } from "@/components/ui/button";
import { Dialog, DialogContent, DialogDescription, DialogHeader, DialogTitle } from "@/components/ui/dialog";

function webLink(text: string): string | null {
    if (!/^https?:\/\//i.test(text) || /\s/.test(text)) return null;
    try {
        const url = new URL(text);
        return url.hostname && !url.username && !url.password ? text : null;
    } catch {
        return null;
    }
}

export function QrDialog({ clipId, imagePath, onClose }: {
    clipId: number;
    imagePath: string;
    onClose: () => void;
}) {
    const { t } = useTranslation();
    const [showProgress, setShowProgress] = useState(false);
    const [results, setResults] = useState<string[]>([]);
    const [phase, setPhase] = useState<"loading" | "done" | "error">("loading");
    const [error, setError] = useState("");
    const [copied, setCopied] = useState<number | null>(null);
    const copyRevision = useRef(0);
    useEffect(() => {
        let active = true;
        copyRevision.current += 1;
        setPhase("loading");
        setError("");
        setCopied(null);
        setShowProgress(false);
        const timer = window.setTimeout(() => { if (active) setShowProgress(true); }, 300);
        void recognizeQrCodes(clipId, imagePath).then(values => {
            if (active) { setResults(values); setPhase("done"); }
        }).catch(reason => {
            if (active) { setError(String(reason)); setPhase("error"); }
        }).finally(() => window.clearTimeout(timer));
        return () => { active = false; copyRevision.current += 1; window.clearTimeout(timer); };
    }, [clipId, imagePath]);
    const message = useCallback((code: string) => ({
        qr_unavailable: t.qrUnavailable, qr_format: t.qrFormat, qr_too_large: t.qrTooLarge,
        qr_invalid_image: t.qrInvalidImage, qr_encoding: t.qrEncoding, qr_busy: t.qrBusy,
        copy: t.qrCopyFailed, open: t.qrOpenFailed,
    }[code] ?? t.qrFailed), [t]);
    const copy = async (text: string, index: number) => {
        const revision = ++copyRevision.current;
        setError("");
        setCopied(null);
        try {
            await navigator.clipboard.writeText(text);
            if (revision === copyRevision.current) setCopied(index);
        } catch {
            if (revision === copyRevision.current) setError("copy");
        }
    };
    const open = async (url: string) => {
        setError("");
        try { await openUrl(url); }
        catch { setError("open"); }
    };
    return (
        <Dialog open onOpenChange={value => { if (!value) onClose(); }}>
            <DialogContent className="max-h-[calc(100dvh-24px)] w-[calc(100%-24px)] max-w-[360px] overflow-y-auto"
                           onContextMenu={event => event.stopPropagation()} onDoubleClick={event => event.stopPropagation()}
                           onPointerDownOutside={event => event.preventDefault()}>
                <DialogHeader>
                    <DialogTitle className="text-sm">{t.qrTitle}</DialogTitle>
                    <DialogDescription className="sr-only">{t.qrTitle}</DialogDescription>
                </DialogHeader>
                {phase === "loading" ? showProgress ? (
                    <div role="status" className="flex items-center gap-2 py-4 text-sm text-muted-foreground">
                        <LoaderCircle className="size-4 shrink-0 animate-spin" />{t.qrWorking}
                    </div>
                ) : null : phase === "done" ? results.length ? (
                    <div className="min-w-0 divide-y">
                        {results.map((text, index) => {
                            const url = webLink(text);
                            return (
                                <div key={index} data-qr-result className="min-w-0 space-y-2 py-3 first:pt-0 last:pb-0">
                                    <textarea
                                        aria-label={`${t.qrTitle} ${index + 1}`}
                                        className="h-32 min-h-24 w-full resize-y rounded-md border bg-background p-2.5 text-sm leading-relaxed outline-none focus-visible:ring-2 focus-visible:ring-ring"
                                        value={text}
                                        onChange={event => {
                                            copyRevision.current += 1;
                                            setResults(current => current.map((value, i) => i === index ? event.target.value : value));
                                            setCopied(null);
                                        }}
                                    />
                                    <div className="flex gap-2">
                                        <Button size="sm" disabled={!text.trim()} onClick={() => void copy(text, index)}>
                                            {copied === index ? <Check className="size-4" /> : <Copy className="size-4" />}
                                            {copied === index ? t.copiedToClipboard : t.copyResult}
                                        </Button>
                                        {url ? <Button size="sm" variant="outline" onClick={() => void open(url)}>
                                            <ExternalLink className="size-4" />{t.openLink}
                                        </Button> : null}
                                    </div>
                                </div>
                            );
                        })}
                    </div>
                ) : <p className="py-4 text-sm text-muted-foreground">{t.qrEmpty}</p> : null}
                {error ? <p role="alert" className="text-xs text-destructive [overflow-wrap:anywhere]">{message(error)}</p> : null}
            </DialogContent>
        </Dialog>
    );
}

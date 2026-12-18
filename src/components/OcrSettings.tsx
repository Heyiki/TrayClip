import { useCallback, useState } from "react";
import { ScanText } from "lucide-react";
import { isOcrInstalling, uninstallOcr } from "@/lib/api";
import { useTranslation } from "@/lib/i18n";
import type { useOcrPlugin } from "@/hooks/useOcrPlugin";
import { OcrDialog, formatBytes } from "./OcrDialog";
import { Button } from "./ui/button";

export function OcrSettings({ ocr }: { ocr: ReturnType<typeof useOcrPlugin> }) {
    const { t, locale } = useTranslation();
    const en = locale === "en";
    const [open, setOpen] = useState(false);
    const close = useCallback(() => setOpen(false), []);
    const [confirm, setConfirm] = useState(false);
    const [busy, setBusy] = useState(false);
    const [error, setError] = useState("");
    const { status, ready, refresh } = ocr;
    const installing = isOcrInstalling();
    const remove = async () => {
        setBusy(true);
        setError("");
        try { await uninstallOcr(); }
        catch (e) { setError(String(e)); }
        finally { await refresh(); setBusy(false); setConfirm(false); }
    };
    return <section className="space-y-2 border-b pb-3 text-xs">
        <div className="flex items-center gap-2 py-1">
            <ScanText className="size-4" /><strong className="flex-1">{t.ocrPlugin}</strong>
            <span className="text-muted-foreground">{installing ? (en ? "Installing" : "安装中")
                : ready ? (en ? "Installed" : "已安装")
                    : status?.installed_bytes ? (en ? "Incomplete" : "待补齐") : status && (en ? "Not installed" : "未安装")}</span>
        </div>
        <p className="leading-5 text-muted-foreground">{en ? "Extract text locally from an image’s context menu. Images stay on this device." : "右键图片即可识别文字。识别在本机完成，图片不会上传。"}</p>
        {status && <>
            <div className="flex flex-wrap gap-x-3 text-muted-foreground">
                {status.installed_bytes > 0 && <span>{en ? "Installed size" : "占用空间"} · {formatBytes(status.installed_bytes)}</span>}
                {!ready && status.engine_available && <span>{en ? "Download" : "需下载"} · {formatBytes((status.engine_ready ? 0 : status.engine_bytes ?? 0) + status.missing_model_bytes)}</span>}
                {ready && <span>{t.ocrEngine} {status.engine_version} · {en ? "Models ready" : "模型已就绪"}</span>}
            </div>
            {!status.engine_available && <p className="text-muted-foreground">{t.ocrUnavailable}</p>}
            {confirm && <p>{en ? "Remove the OCR engine and models? Images will be kept." : "卸载 OCR 引擎和模型？原图片会保留。"}</p>}
            <div className="flex flex-wrap gap-2">
                {!confirm && !ready && status.engine_available && <Button size="sm" disabled={busy} onClick={() => setOpen(true)}>
                    {installing ? (en ? "View progress" : "查看进度") : status.installed_bytes ? (en ? "Repair" : "补齐组件") : (en ? "Install" : "安装插件")}
                </Button>}
                {status.installed_bytes > 0 && !installing && <Button size="sm" variant="ghost" className="text-destructive" disabled={busy}
                                                                      onClick={() => confirm ? void remove() : setConfirm(true)}>
                    {confirm ? (en ? "Confirm" : "确认卸载") : (en ? "Uninstall" : "卸载插件")}
                </Button>}
                {confirm && <Button size="sm" variant="ghost" disabled={busy} onClick={() => setConfirm(false)}>{t.cancel}</Button>}
            </div>
        </>}
        {ocr.error && <Button size="sm" variant="outline" onClick={refresh}>{t.ocrRetry}</Button>}
        {(error || ocr.error) && <p role="alert" className="break-all text-destructive">{error || ocr.error}</p>}
        {open && <OcrDialog refresh={refresh} onClose={close} />}
    </section>;
}

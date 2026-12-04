import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Link } from "lucide-react";
import { useTranslation } from "./lib/i18n";
import { Button } from "@/components/ui/button";

interface ToastPayload {
  url: string;
  revision: number;
}

export default function UrlToast() {
  const { t } = useTranslation();
  const [url, setUrl] = useState("");
  const revision = useRef(0);
  const shown = useRef(false);
  const opening = useRef(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    const saved = localStorage.getItem("trayclip-theme") || "light";
    document.documentElement.setAttribute("data-theme", saved);
    const style = document.createElement("style");
    style.textContent = "html,body,#root{margin:0;padding:0;height:100%;background:transparent}";
    document.head.appendChild(style);
    let unlistenTheme: (() => void) | undefined;
    let cancelled = false;
    listen<string>("theme://changed", (e) => {
      document.documentElement.setAttribute("data-theme", e.payload);
    }).then((fn) => {
      if (cancelled) fn();
      else unlistenTheme = fn;
    });
    return () => {
      cancelled = true;
      unlistenTheme?.();
      style.remove();
    };
  }, []);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    const receive = (payload: ToastPayload) => {
      if (cancelled || payload.revision <= revision.current) return;
      revision.current = payload.revision;
      setUrl(payload.url);
    };
    void (async () => {
      const stop = await listen<ToastPayload>("url-toast://show", event => receive(event.payload));
      if (cancelled) { stop(); return; }
      unlisten = stop;
      // Listen first: a newer link can arrive while this command is in flight.
      const generation = Number(new URLSearchParams(location.search).get("toastGeneration"));
      receive(await invoke<ToastPayload>("url_toast_ready", { generation }));
    })().catch(error => {
      console.error("[TrayClip] URL toast initialization failed:", error);
      if (!cancelled) void getCurrentWindow().close();
    });
    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  useEffect(() => {
    if (!url || shown.current) return;
    shown.current = true;
    void getCurrentWindow().show().then(() => getCurrentWindow().setFocus()).catch(error => {
      console.error("[TrayClip] URL toast show failed:", error);
      void getCurrentWindow().close();
    });
  }, [url]);

  const dismiss = useCallback(async () => {
    await getCurrentWindow().close();
  }, []);

  const handleOpen = useCallback(async () => {
    if (!url || opening.current) return;
    opening.current = true;
    setBusy(true);
    try {
      try { await openUrl(url); } catch (e) { console.error("Failed to open URL:", e); }
      await dismiss();
    } finally {
      opening.current = false;
      setBusy(false);
    }
  }, [url, dismiss]);

  if (!url) return null;

  const display = url.replace(/^https?:\/\//, "");

  return (
      <div className="flex h-full items-center gap-2 rounded-lg border border-border/50 bg-card px-3 py-0 shadow-md">
        <div className="flex h-5 w-5 flex-shrink-0 items-center justify-center rounded bg-primary/10 text-primary">
          <Link className="h-3 w-3" />
        </div>
        <span className="flex-1 overflow-hidden text-ellipsis whitespace-nowrap text-[11px] text-muted-foreground" title={url}>
        {display}
      </span>
        <Button size="sm" className="h-6 flex-shrink-0 px-2 text-[11px]" disabled={busy} onClick={() => void handleOpen()}>
          {t.openLink}
        </Button>
      </div>
  );
}

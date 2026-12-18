import { createContext, useCallback, useEffect, useRef, useState } from "react";
import { getOcrStatus, type OcrStatus } from "@/lib/api";

export const OcrReady = createContext(false);

export function useOcrPlugin() {
    const [status, setStatus] = useState<OcrStatus>();
    const [error, setError] = useState("");
    const request = useRef(0);
    const refresh = useCallback(async () => {
        const id = ++request.current;
        try {
            const next = await getOcrStatus();
            if (id === request.current) {
                setStatus(next);
                setError("");
            }
        } catch (e) {
            if (id === request.current) {
                setStatus(undefined);
                setError(String(e));
            }
        }
    }, []);
    useEffect(() => { void refresh(); }, [refresh]);
    return { status, error, refresh, ready: !!(status?.engine_ready && status.models_ready) };
}

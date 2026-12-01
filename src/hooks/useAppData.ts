import { useCallback, useEffect, useRef, useState } from "react";
import { message, open, save } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
    backupData,
    clearHistory,
    deleteClip,
    deleteGroup,
    getConfig,
    listClips,
    listGroups,
    moveClipToGroup,
    hideWindow,
    pinToggle,
    recopyClip,
    restoreBackup,
    saveGroup,
    updateSettings,
} from "@/lib/api";
import { CLIP_TYPE_FILTER_VALUES, FALLBACK_BOOTSTRAP } from "@/lib/constants";
import type { AppSettings, BootstrapPayload, ClipContentType, ClipTypeFilter, ListClipsRequest } from "@/lib/types";

const CLIPS_PAGE_SIZE = 50;

// One place that assembles a page request, so fetching another page can never drop the
// keyword, the group or the type filter the current list is already limited by.
const clipsQuery = (
    page: number,
    groupId: number | null,
    keyword: string,
    contentTypes: ClipContentType[] | undefined,
): ListClipsRequest => ({
    page,
    page_size: CLIPS_PAGE_SIZE,
    keyword: keyword || undefined,
    group_id: groupId ?? undefined,
    content_types: contentTypes,
});

export function useAppData() {
    const [state, setState] = useState<BootstrapPayload>(FALLBACK_BOOTSTRAP);
    const [selectedGroupId, setSelectedGroupId] = useState<number | null>(() => {
        const saved = localStorage.getItem("trayclip-selected-group");
        if (saved === null || saved === "null") return null;
        const n = Number(saved);
        return Number.isNaN(n) ? null : n;
    });
    const [loaded, setLoaded] = useState(false);
    const [loadedClipsKeyword, setLoadedClipsKeyword] = useState("");
    const [typeFilter, setTypeFilterState] = useState<ClipTypeFilter>(() => {
        const saved = localStorage.getItem("trayclip-filter-type");
        return saved === "text" || saved === "image" || saved === "file" ? saved : "all";
    });
    const [scrollResetKey, setScrollResetKey] = useState(0);
    const initialLoadDone = useRef(false);
    const settingsRef = useRef(state.settings);
    const selectedGroupIdRef = useRef(selectedGroupId);
    const isDragging = useRef(false);
    const clipsPageRef = useRef(1);
    const clipsHasMoreRef = useRef(false);
    const clipsLoadingRef = useRef(false);
    const clipsRequestIdRef = useRef(0);
    const clipsKeywordRef = useRef("");
    const clipsTypeRef = useRef<ClipTypeFilter>(typeFilter);

    // Keep refs in sync
    useEffect(() => { settingsRef.current = state.settings; }, [state.settings]);
    useEffect(() => {
        selectedGroupIdRef.current = selectedGroupId;
        localStorage.setItem("trayclip-selected-group", String(selectedGroupId));
    }, [selectedGroupId]);

    // Written synchronously rather than in an effect: the reload started by the same click
    // runs before effects do, and would otherwise read the previous filter.
    const setTypeFilter = useCallback((next: ClipTypeFilter) => {
        clipsTypeRef.current = next;
        localStorage.setItem("trayclip-filter-type", next);
        setTypeFilterState(next);
    }, []);

    // --- Data loading ---
    const loadConfig = useCallback(async () => {
        try {
            const cfg = await getConfig();
            setState((prev) => ({ ...prev, ...cfg }));
        } catch { /* ignore */ }
    }, []);

    const loadGroups = useCallback(async () => {
        try {
            const groups = await listGroups();
            setState((prev) => ({ ...prev, groups }));
        } catch { /* ignore */ }
    }, []);

    const loadClips = useCallback(async (groupId?: number | null, keyword?: string) => {
        const requestId = ++clipsRequestIdRef.current;
        clipsLoadingRef.current = true;
        try {
            const gid = groupId === undefined ? selectedGroupIdRef.current : groupId;
            const query = keyword === undefined ? clipsKeywordRef.current : keyword.trim();
            clipsKeywordRef.current = query;
            const clips = await listClips(clipsQuery(1, gid, query, CLIP_TYPE_FILTER_VALUES[clipsTypeRef.current]));
            if (requestId !== clipsRequestIdRef.current) return;
            clipsPageRef.current = 1;
            clipsHasMoreRef.current = clips.has_more;
            setState((prev) => ({ ...prev, clips }));
            setLoadedClipsKeyword(query);
        } catch { /* ignore */ }
        finally {
            if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
        }
    }, []);

    const loadMoreClips = useCallback(async () => {
        if (clipsLoadingRef.current || !clipsHasMoreRef.current) return;
        const requestId = clipsRequestIdRef.current;
        const nextPage = clipsPageRef.current + 1;
        const query = clipsKeywordRef.current;
        clipsLoadingRef.current = true;
        try {
            const nextClips = await listClips(clipsQuery(nextPage, selectedGroupIdRef.current, query, CLIP_TYPE_FILTER_VALUES[clipsTypeRef.current]));
            if (requestId !== clipsRequestIdRef.current) return;
            clipsPageRef.current = nextPage;
            clipsHasMoreRef.current = nextClips.has_more;
            setState((prev) => ({
                ...prev,
                clips: {
                    items: [...prev.clips.items, ...nextClips.items],
                    total: nextClips.total,
                    has_more: nextClips.has_more,
                },
            }));
        } catch { /* ignore */ }
        finally {
            if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
        }
    }, []);

    const reloadLoadedClips = useCallback(async () => {
        const requestId = ++clipsRequestIdRef.current;
        const loadedPage = Math.max(1, clipsPageRef.current);
        const query = clipsKeywordRef.current;
        clipsLoadingRef.current = true;
        try {
            const responses = await Promise.all(
                Array.from({ length: loadedPage }, (_, index) =>
                    listClips(clipsQuery(index + 1, selectedGroupIdRef.current, query, CLIP_TYPE_FILTER_VALUES[clipsTypeRef.current])),
                ),
            );
            if (requestId !== clipsRequestIdRef.current) return;
            const lastResponse = responses[responses.length - 1];
            setState((prev) => ({
                ...prev,
                clips: {
                    items: responses.flatMap((response) => response.items),
                    total: lastResponse.total,
                    has_more: lastResponse.has_more,
                },
            }));
            clipsPageRef.current = loadedPage;
            clipsHasMoreRef.current = lastResponse.has_more;
            setLoadedClipsKeyword(query);
        } catch { /* ignore */ }
        finally {
            if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
        }
    }, []);

    const loadAll = useCallback(async () => {
        const requestId = ++clipsRequestIdRef.current;
        clipsLoadingRef.current = true;
        for (let i = 0; i < 3; i++) {
            try {
                const [cfg, groups, clips] = await Promise.all([
                    getConfig(),
                    listGroups(),
                    listClips(clipsQuery(1, selectedGroupIdRef.current, clipsKeywordRef.current, CLIP_TYPE_FILTER_VALUES[clipsTypeRef.current])),
                ]);
                if (requestId !== clipsRequestIdRef.current) return;
                clipsPageRef.current = 1;
                clipsHasMoreRef.current = clips.has_more;
                setState({ ...cfg, groups, clips });
                setLoadedClipsKeyword(clipsKeywordRef.current);
                clipsLoadingRef.current = false;
                return;
            } catch {
                if (i < 2) await new Promise((r) => setTimeout(r, 100));
            }
        }
        if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
    }, []);

    // Startup: load everything, then show window
    useEffect(() => {
        void loadAll().then(() => setScrollResetKey((k) => k + 1)).finally(() => {
            initialLoadDone.current = true;
            setLoaded(true);
            const win = getCurrentWindow();
            void win.show();
            void win.setFocus();
        });
    }, [loadAll]);

    // Reload on focus
    useEffect(() => {
        let unlisten: (() => void) | undefined;
        let cancelled = false;
        getCurrentWindow().onFocusChanged(({ payload: focused }) => {
            if (focused && initialLoadDone.current && !isDragging.current) { void loadClips(); }
        }).then((fn) => {
            if (cancelled) { fn(); return; }
            unlisten = fn;
        });
        return () => { cancelled = true; unlisten?.(); };
    }, [loadClips]);

    // --- Settings ---
    const saveSettings = useCallback(async (next: AppSettings) => {
        try {
            setState((current) => ({ ...current, settings: next }));
            const updated = await updateSettings(next);
            setState((current) => ({ ...current, settings: updated }));
        } catch (e) {
            console.error("[TrayClip] saveSettings failed:", e);
        }
    }, []);

    // --- CRUD ---
    const createGroup = useCallback(async (name: string) => {
        if (state.groups.some((g) => g.name === name)) return;
        await saveGroup(null, name);
        await loadGroups();
    }, [state.groups, loadGroups]);

    const renameGroup = useCallback(async (groupId: number, name: string) => {
        if (state.groups.some((g) => g.name === name && g.id !== groupId)) return;
        await saveGroup(groupId, name);
        await loadGroups();
    }, [state.groups, loadGroups]);

    const deleteGroupConfirmed = useCallback(async (groupId: number) => {
        await deleteGroup(groupId);
        if (selectedGroupId === groupId) setSelectedGroupId(null);
        await Promise.all([loadGroups(), loadClips()]);
    }, [selectedGroupId, loadGroups, loadClips]);

    const deleteClipConfirmed = useCallback(async (clipId: number) => {
        await deleteClip(clipId);
        await reloadLoadedClips();
    }, [reloadLoadedClips]);

    const clearHistoryConfirmed = useCallback(async () => {
        await clearHistory();
        await loadClips();
    }, [loadClips]);

    const handleBackup = useCallback(async () => {
        const filePath = await save({
            filters: [{ name: "ZIP", extensions: ["zip"] }],
            defaultPath: `trayclip-backup-${new Date().toISOString().slice(0, 10)}.zip`,
        });
        if (!filePath) return;
        try {
            await backupData(filePath);
        } catch (error) {
            // The backend refuses archives it could not restore, so the verdict has to reach
            // the user instead of dying as an unhandled rejection.
            console.error("[TrayClip] backup failed:", error);
            await message(String(error), { title: "TrayClip", kind: "error" });
        }
    }, []);

    const restoreConfirmed = useCallback(async () => {
        const filePath = await open({
            multiple: false,
            filters: [{ name: "TrayClip Backup", extensions: ["zip"] }],
        });
        if (!filePath) return;
        try {
            await restoreBackup(filePath as string);
            await loadAll();
        } catch (error) {
            console.error("[TrayClip] restore failed:", error);
            await message(String(error), { title: "TrayClip", kind: "error" });
        }
    }, [loadAll]);

    const handleRecopy = useCallback(async (clipId: number) => {
        await recopyClip(clipId);
        if (settingsRef.current.quick_paste === 1) {
            await hideWindow(true);
            return;
        }
        if (settingsRef.current.quick_paste === 2) {
            await hideWindow(false);
            return;
        }
        await loadClips();
    }, [loadClips, settingsRef]);

    const handlePinToggle = useCallback((clipId: number, pinned: boolean) => {
        void pinToggle(clipId, pinned).then(() => loadClips());
    }, [loadClips]);

    const handleMoveGroup = useCallback((clipId: number, groupId: number | null) => {
        void moveClipToGroup(clipId, groupId).then(() => loadClips());
    }, [loadClips]);

    return {
        state,
        selectedGroupId,
        setSelectedGroupId,
        typeFilter,
        setTypeFilter,
        loaded,
        loadedClipsKeyword,
        scrollResetKey,
        initialLoadDone,
        settingsRef,
        isDragging,
        loadConfig,
        loadClips,
        loadMoreClips,
        reloadLoadedClips,
        loadAll,
        saveSettings,
        createGroup,
        renameGroup,
        deleteGroupConfirmed,
        deleteClipConfirmed,
        clearHistoryConfirmed,
        handleBackup,
        restoreConfirmed,
        handleRecopy,
        handlePinToggle,
        handleMoveGroup,
    };
}

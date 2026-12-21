import { listen } from "@tauri-apps/api/event";
import { useCallback, useEffect, useRef, useState } from "react";
import { message, open, save } from "@tauri-apps/plugin-dialog";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
    backupData,
    clearHistory,
    deleteClip,
    deleteGroup,
    listClips,
    listGroups,
    moveClipToGroup,
    hideWindow,
    pinToggle,
    recopyClip,
    recopyClipsText,
    restoreBackup,
    saveGroup,
} from "@/lib/api";
import { useSettings } from "@/hooks/useSettings";
import { CLIP_TYPE_FILTER_VALUES, FALLBACK_BOOTSTRAP } from "@/lib/constants";
import type { BootstrapPayload, ClipContentType, ClipTypeFilter, ListClipsRequest, ListClipsResponse } from "@/lib/types";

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
    const settings = useSettings();
    const { settingsRef, loadConfig } = settings;
    const [state, setState] = useState<Pick<BootstrapPayload, "clips" | "groups">>(() => ({
        clips: FALLBACK_BOOTSTRAP.clips,
        groups: FALLBACK_BOOTSTRAP.groups,
    }));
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
    const selectedGroupIdRef = useRef(selectedGroupId);
    const isDragging = useRef(false);
    const clipsPageRef = useRef(1);
    const clipsHasMoreRef = useRef(false);
    const clipsLoadingRef = useRef(false);
    const clipsRequestIdRef = useRef(0);
    const clipsKeywordRef = useRef("");
    const clipsTypeRef = useRef<ClipTypeFilter>(typeFilter);

    // Keep refs in sync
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
    const loadGroups = useCallback(async () => {
        try {
            const groups = await listGroups();
            setState((prev) => ({ ...prev, groups }));
        } catch { /* ignore */ }
    }, []);

    useEffect(() => {
        const off = listen("groups://updated", async () => {
            const groups = await listGroups();
            setState(prev => ({ ...prev, groups }));
            setSelectedGroupId(id => groups.some(group => group.id === id) ? id : null);
        });
        return () => { void off.then(fn => fn()); };
    }, []);

    const commitClips = useCallback((clips: ListClipsResponse, page: number, keyword: string, append = false) => {
        clipsPageRef.current = page;
        clipsHasMoreRef.current = clips.has_more;
        setState(prev => ({
            ...prev,
            clips: append ? { ...clips, items: [...prev.clips.items, ...clips.items] } : clips,
        }));
        setLoadedClipsKeyword(keyword);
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
            commitClips(clips, 1, query);
        } catch { /* ignore */ }
        finally {
            if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
        }
    }, [commitClips]);

    const loadMoreClips = useCallback(async () => {
        if (clipsLoadingRef.current || !clipsHasMoreRef.current) return;
        const requestId = clipsRequestIdRef.current;
        const nextPage = clipsPageRef.current + 1;
        const query = clipsKeywordRef.current;
        clipsLoadingRef.current = true;
        try {
            const nextClips = await listClips(clipsQuery(nextPage, selectedGroupIdRef.current, query, CLIP_TYPE_FILTER_VALUES[clipsTypeRef.current]));
            if (requestId !== clipsRequestIdRef.current) return;
            commitClips(nextClips, nextPage, query, true);
        } catch { /* ignore */ }
        finally {
            if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
        }
    }, [commitClips]);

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
            commitClips({
                ...lastResponse,
                items: responses.flatMap(response => response.items),
            }, loadedPage, query);
        } catch { /* ignore */ }
        finally {
            if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
        }
    }, [commitClips]);

    const loadAll = useCallback(async () => {
        const requestId = ++clipsRequestIdRef.current;
        clipsLoadingRef.current = true;
        const query = clipsKeywordRef.current;
        const request = clipsQuery(1, selectedGroupIdRef.current, query, CLIP_TYPE_FILTER_VALUES[clipsTypeRef.current]);
        for (let i = 0; i < 3; i++) {
            try {
                const [, groups, clips] = await Promise.all([
                    loadConfig(),
                    listGroups(),
                    listClips(request),
                ]);
                if (requestId !== clipsRequestIdRef.current) return;
                setState(prev => ({ ...prev, groups }));
                commitClips(clips, 1, query);
                clipsLoadingRef.current = false;
                return;
            } catch {
                if (i < 2) await new Promise((r) => setTimeout(r, 100));
            }
        }
        if (requestId === clipsRequestIdRef.current) clipsLoadingRef.current = false;
    }, [loadConfig, commitClips]);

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

    const afterCopy = useCallback(async () => {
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

    const handleRecopy = useCallback(async (clipId: number) => {
        await recopyClip(clipId);
        await afterCopy();
    }, [afterCopy]);

    const handleMergeCopy = useCallback(async (clipIds: number[]) => {
        await recopyClipsText(clipIds);
        await afterCopy();
    }, [afterCopy]);

    const handlePinToggle = useCallback((clipId: number, pinned: boolean) => {
        void pinToggle(clipId, pinned).then(() => loadClips());
    }, [loadClips]);

    const handleMoveGroup = useCallback((clipId: number, groupId: number | null) => {
        void moveClipToGroup(clipId, groupId).then(() => loadClips());
    }, [loadClips]);

    return {
        state: { ...state, ...settings.config },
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
        loadClips,
        loadMoreClips,
        reloadLoadedClips,
        loadAll,
        saveSettings: settings.saveSettings,
        saveExclusions: settings.saveExclusions,
        saveHotkey: settings.saveHotkey,
        saveError: settings.saveError,
        dismissSaveError: settings.dismissSaveError,
        createGroup,
        renameGroup,
        deleteGroupConfirmed,
        deleteClipConfirmed,
        clearHistoryConfirmed,
        handleBackup,
        restoreConfirmed,
        handleRecopy,
        handleMergeCopy,
        handlePinToggle,
        handleMoveGroup,
    };
}

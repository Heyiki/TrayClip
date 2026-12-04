import { useCallback, useEffect, useRef, useState } from "react";
import type { ClipListItem } from "@/lib/types";

export const isTextClip = (clip: ClipListItem) =>
    clip.content_type === "plain_text" || clip.content_type === "rich_text";

interface Selection {
    activeId: number | null;
    anchorId: number | null;
    ids: number[];
}

export function useClipSelection(clips: ClipListItem[]) {
    const [selection, setSelection] = useState<Selection>({ activeId: null, anchorId: null, ids: [] });
    // Keyboard events and in-flight copies need the latest snapshot before React renders.
    const selectionRef = useRef(selection);
    const commit = useCallback((next: Selection) => {
        selectionRef.current = next;
        setSelection(next);
    }, []);
    const clearSelection = useCallback(() => {
        const current = selectionRef.current;
        commit({ ...current, anchorId: current.activeId, ids: [] });
    }, [commit]);
    const reset = useCallback(() => {
        commit({ activeId: null, anchorId: null, ids: [] });
    }, [commit]);
    const focusIndex = useCallback((index: number) => {
        const id = clips[index].id;
        commit({ activeId: id, anchorId: id, ids: [] });
    }, [clips, commit]);
    const toggle = useCallback((index: number) => {
        const id = clips[index].id;
        const ids = selectionRef.current.ids;
        commit({ activeId: id, anchorId: id,
            ids: ids.includes(id) ? ids.filter(selected => selected !== id) : [...ids, id] });
    }, [clips, commit]);
    const selectRange = useCallback((index: number) => {
        const current = selectionRef.current;
        const anchor = clips.findIndex(clip => clip.id === (current.anchorId ?? current.activeId));
        const start = anchor < 0 ? index : anchor;
        commit({
            activeId: clips[index].id,
            anchorId: clips[start].id,
            ids: clips.slice(Math.min(start, index), Math.max(start, index) + 1).filter(isTextClip).map(clip => clip.id),
        });
    }, [clips, commit]);
    const getActiveIndex = useCallback(() =>
        clips.findIndex(clip => clip.id === selectionRef.current.activeId), [clips]);

    useEffect(() => {
        const current = selectionRef.current;
        const available = new Map(clips.map(clip => [clip.id, clip]));
        const activeId = current.activeId !== null && available.has(current.activeId) ? current.activeId : null;
        const anchorId = current.anchorId !== null && available.has(current.anchorId) ? current.anchorId : null;
        const surviving = current.ids.filter(id => {
            const clip = available.get(id);
            return clip && isTextClip(clip);
        });
        if (activeId !== current.activeId || anchorId !== current.anchorId || surviving.length !== current.ids.length) {
            commit({ activeId, anchorId, ids: surviving.length === current.ids.length ? current.ids : surviving });
        }
    }, [clips, commit]);

    return {
        selectionRef,
        selectedIds: selection.ids,
        selectedIndex: clips.findIndex(clip => clip.id === selection.activeId),
        getActiveIndex, clearSelection, reset, focusIndex, toggle, selectRange,
    };
}

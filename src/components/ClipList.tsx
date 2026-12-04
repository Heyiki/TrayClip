import { useEffect, useRef, useState, useCallback } from "react";
import { useVirtualizer } from "@tanstack/react-virtual";
import type { AppSettings, ClipGroup, ClipListItem } from "@/lib/types";
import { useTranslation } from "@/lib/i18n";
import { ClipCard } from "@/components/ClipCard";
import { Button } from "@/components/ui/button";
import { hasKeyboardOverlay, hasPrimaryModifier } from "@/lib/keyboard";
import { isMac } from "@/lib/platform";
import { Copy, X } from "lucide-react";
import { Toast } from "@/components/ui/toast";

const isText = (clip: ClipListItem) => clip.content_type === "plain_text" || clip.content_type === "rich_text";

interface ClipListProps {
    clips: ClipListItem[];
    groups: ClipGroup[];
    showGroupName?: boolean;
    settings: AppSettings;
    scrollRef?: React.RefObject<HTMLDivElement | null>;
    onRecopy: (clipId: number) => void;
    onMergeCopy: (clipIds: number[]) => Promise<void>;
    selectionResetKey?: string;
    onPinToggle: (clipId: number, pinned: boolean) => void;
    onMoveGroup: (clipId: number, groupId: number | null) => void;
    onDelete: (clipId: number) => void;
    onExcludeApp?: (app: import("@/lib/types").SourceApp) => void;
    onLoadMore?: () => Promise<void>;
    scrollResetKey: number;
    searchNavigationReady?: boolean;
    /** Whether a keyword, a group or a type narrows the list; drives the empty state copy. */
    filtered?: boolean;
    onClearFilters?: () => void;
}

export function ClipList({
                             clips,
                             groups,
                             showGroupName = true,
                             settings,
                             scrollRef,
                             onRecopy,
                             onMergeCopy,
                             selectionResetKey,
                             onPinToggle,
                             onMoveGroup,
                             onDelete,
                             onExcludeApp,
                             onLoadMore,
                             scrollResetKey,
                             searchNavigationReady = true,
                             filtered = false,
                             onClearFilters,
                         }: ClipListProps) {
    const { t } = useTranslation();
    const [now, setNow] = useState(Date.now);
    const [selectedIndex, setSelectedIndex] = useState(-1);
    const selectedIndexRef = useRef(selectedIndex);
    const activeIdRef = useRef<number | null>(null);
    const anchorIdRef = useRef<number | null>(null);
    const [selectedIds, setSelectedIds] = useState<number[]>([]);
    const selectedIdsRef = useRef<number[]>([]);
    const [mergeError, setMergeError] = useState<string | null>(null);
    const [merging, setMerging] = useState(false);
    const mergingRef = useRef(false);
    const pendingDeltaRef = useRef(0);
    const flushRafRef = useRef(0);
    const internalRef = useRef<HTMLDivElement>(null);
    const scrollElement = scrollRef ?? internalRef;

    const updateSelection = useCallback((ids: number[]) => {
        selectedIdsRef.current = ids;
        setSelectedIds(ids);
        setMergeError(null);
    }, []);
    const clearSelection = useCallback(() => {
        updateSelection([]);
        anchorIdRef.current = activeIdRef.current;
    }, [updateSelection]);
    const mergeCopy = useCallback(async () => {
        if (mergingRef.current) return;
        const selection = selectedIdsRef.current;
        const ids = clips.filter(clip => selection.includes(clip.id) && isText(clip)).map(clip => clip.id);
        if (!ids.length) return;
        mergingRef.current = true;
        setMerging(true);
        setMergeError(null);
        try {
            await onMergeCopy(ids);
            if (selectedIdsRef.current === selection) clearSelection();
        } catch (error) {
            console.error("[TrayClip] merged copy failed:", error);
            if (selectedIdsRef.current === selection) setMergeError(t.mergeCopyFailed);
        } finally {
            mergingRef.current = false;
            setMerging(false);
        }
    }, [clips, onMergeCopy, clearSelection, t.mergeCopyFailed]);
    const selectRange = useCallback((index: number) => {
        const anchor = clips.findIndex(clip => clip.id === anchorIdRef.current);
        const start = anchor < 0 ? index : anchor;
        if (anchor < 0) anchorIdRef.current = clips[index].id;
        updateSelection(clips.slice(Math.min(start, index), Math.max(start, index) + 1).filter(isText).map(clip => clip.id));
    }, [clips, updateSelection]);
    const selectRow = (event: React.MouseEvent, index: number) => {
        const target = event.target as HTMLElement;
        if (event.button !== 0 || target.closest("[role='dialog'], [role='alertdialog'], [role='menu']")) return;
        const primary = !event.altKey && (isMac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey);
        const modified = event.shiftKey || primary;
        if (!modified && target.closest("button, input, textarea, a, [role='combobox']")) return;
        if (modified) {
            event.preventDefault();
            event.stopPropagation();
            if (!isText(clips[index])) return;
        }
        cancelAnimationFrame(flushRafRef.current);
        flushRafRef.current = 0;
        pendingDeltaRef.current = 0;
        activeIdRef.current = clips[index].id;
        selectedIndexRef.current = index;
        setSelectedIndex(index);
        scrollElement.current?.focus({ preventScroll: true });
        if (event.shiftKey) {
            selectRange(index);
        } else if (primary) {
            const id = clips[index].id;
            updateSelection(selectedIdsRef.current.includes(id)
                ? selectedIdsRef.current.filter(selected => selected !== id)
                : [...selectedIdsRef.current, id]);
            anchorIdRef.current = id;
        } else {
            clearSelection();
            anchorIdRef.current = clips[index].id;
        }
    };

    useEffect(() => {
        const surviving = selectedIdsRef.current.filter(id => clips.some(clip => clip.id === id && isText(clip)));
        if (surviving.length !== selectedIdsRef.current.length) updateSelection(surviving);
        const index = clips.findIndex(clip => clip.id === activeIdRef.current);
        selectedIndexRef.current = index;
        setSelectedIndex(index);
        if (index < 0) activeIdRef.current = null;
        if (!clips.some(clip => clip.id === anchorIdRef.current)) anchorIdRef.current = null;
    }, [clips, updateSelection]);

    useEffect(() => {
        clearSelection();
    }, [selectionResetKey, clearSelection]);

    useEffect(() => {
        setNow(Date.now());
    }, [clips]);

    useEffect(() => {
        const refresh = () => {
            if (!document.hidden) setNow(Date.now());
        };
        const timer = window.setInterval(refresh, 60_000);
        window.addEventListener("focus", refresh);
        document.addEventListener("visibilitychange", refresh);
        return () => {
            window.clearInterval(timer);
            window.removeEventListener("focus", refresh);
            document.removeEventListener("visibilitychange", refresh);
        };
    }, []);

    const virtualizer = useVirtualizer({
        count: clips.length,
        getItemKey: index => clips[index].id,
        getScrollElement: () => scrollElement.current,
        estimateSize: () => 90,
        overscan: 5,
        paddingEnd: selectedIds.length > 0 ? 64 : 0,
        scrollPaddingEnd: selectedIds.length > 0 ? 64 : 0,
        measureElement: (el) => {
            const style = window.getComputedStyle(el);
            const margin = parseFloat(style.marginTop) + parseFloat(style.marginBottom);
            return el.getBoundingClientRect().height + margin;
        },
    });

    useEffect(() => {
        cancelAnimationFrame(flushRafRef.current);
        flushRafRef.current = 0;
        pendingDeltaRef.current = 0;
        setSelectedIndex(-1);
        selectedIndexRef.current = -1;
        activeIdRef.current = null;
        anchorIdRef.current = null;
        clearSelection();
        virtualizer.scrollToIndex(0, { align: "start" });
    }, [scrollResetKey]);

    useEffect(() => {
        if (!onLoadMore) return;
        const element = scrollElement.current;
        if (!element) return;
        const handleScroll = () => {
            const distanceToBottom = element.scrollHeight - element.scrollTop - element.clientHeight;
            if (distanceToBottom < 240) void onLoadMore();
        };
        element.addEventListener("scroll", handleScroll, { passive: true });
        handleScroll();
        return () => element.removeEventListener("scroll", handleScroll);
    }, [clips.length, onLoadMore, scrollElement]);

    useEffect(() => {
        const handleKeydown = (e: KeyboardEvent) => {
            if (clips.length === 0 || e.defaultPrevented || e.isComposing || document.hidden || hasKeyboardOverlay()) return;
            const target = e.target instanceof HTMLElement ? e.target : null;
            // The type filter popup and the group strip own Enter and the arrow keys while they
            // have focus; without this the list would recopy a clip or move its selection
            // underneath them.
            if (target?.closest(
                "[data-slot='select-content'], [data-slot='select-trigger'], [data-slot='dropdown-menu-content'], "
                + "[data-slot='dropdown-menu-trigger'], [data-slot='context-menu-content'], [data-slot='group-bar']",
            )) return;
            const editable = target?.tagName === "INPUT" || target?.tagName === "TEXTAREA" || target?.isContentEditable;
            if (editable && !target?.matches("[data-clip-search]")) return;
            if (e.key === "Enter" && target?.closest("button, a, [role='combobox']")) return;
            if (hasPrimaryModifier(e) && /^[1-9]$/.test(e.key)) {
                e.preventDefault();
                const clip = clips[Number(e.key) - 1];
                if (clip && !e.repeat) onRecopy(clip.id);
                return;
            }
            if (!editable && !e.ctrlKey && !e.metaKey && !e.altKey) {
                if (e.key === "Escape" && selectedIdsRef.current.length) {
                    e.preventDefault();
                    clearSelection();
                    return;
                }
                if (!e.shiftKey && e.key === "Enter" && selectedIdsRef.current.length) {
                    e.preventDefault();
                    if (!e.repeat) void mergeCopy();
                    return;
                }
                if (e.shiftKey && (e.key === "ArrowDown" || e.key === "ArrowUp")) {
                    e.preventDefault();
                    const delta = e.key === "ArrowDown" ? 1 : -1;
                    const current = selectedIndexRef.current;
                    let next = current < 0 ? (delta > 0 ? 0 : clips.length - 1) : current + delta;
                    while (next >= 0 && next < clips.length && !isText(clips[next])) next += delta;
                    if (next < 0 || next >= clips.length) return;
                    if (anchorIdRef.current === null && current >= 0) anchorIdRef.current = clips[current].id;
                    selectRange(next);
                    activeIdRef.current = clips[next].id;
                    selectedIndexRef.current = next;
                    setSelectedIndex(next);
                    virtualizer.scrollToIndex(next, { align: "auto" });
                    return;
                }
            }
            if (e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return;
            if (editable) {
                if (e.key !== "ArrowDown" || !searchNavigationReady) return;
                e.preventDefault();
                cancelAnimationFrame(flushRafRef.current);
                flushRafRef.current = 0;
                pendingDeltaRef.current = 0;
                selectedIndexRef.current = 0;
                activeIdRef.current = clips[0].id;
                anchorIdRef.current = clips[0].id;
                clearSelection();
                setSelectedIndex(0);
                scrollElement.current?.focus({ preventScroll: true });
                virtualizer.scrollToIndex(0, { align: "auto" });
                return;
            }
            // Focused row controls handle Enter themselves, independent of the arrow selection.
            if (target?.closest("[data-clip-card]") && e.key === "Enter") return;
            if (e.key === "Enter" && selectedIndexRef.current >= 0 && clips[selectedIndexRef.current]) {
                e.preventDefault();
                onRecopy(clips[selectedIndexRef.current].id);
                return;
            }
            if (!target) return;
            if (e.key === "ArrowDown") {
                e.preventDefault();
                clearSelection();
                pendingDeltaRef.current += 1;
            } else if (e.key === "ArrowUp") {
                e.preventDefault();
                clearSelection();
                pendingDeltaRef.current -= 1;
            } else {
                return;
            }
            if (!flushRafRef.current) {
                flushRafRef.current = requestAnimationFrame(() => {
                    flushRafRef.current = 0;
                    const delta = pendingDeltaRef.current;
                    pendingDeltaRef.current = 0;
                    if (delta === 0) return;
                    setSelectedIndex((prev) => {
                        const next = prev === -1 ? 0 : prev + delta;
                        const clamped = Math.max(0, Math.min(clips.length - 1, next));
                        selectedIndexRef.current = clamped;
                        activeIdRef.current = clips[clamped].id;
                        anchorIdRef.current = clips[clamped].id;
                        virtualizer.scrollToIndex(clamped, { align: "auto" });
                        return clamped;
                    });
                });
            }
        };
        document.addEventListener("keydown", handleKeydown, true);
        return () => {
            document.removeEventListener("keydown", handleKeydown, true);
            cancelAnimationFrame(flushRafRef.current);
            flushRafRef.current = 0;
            pendingDeltaRef.current = 0;
        };
    }, [clips, onRecopy, scrollElement, searchNavigationReady, virtualizer, clearSelection, mergeCopy, selectRange]);

    const measureRef = useCallback(
        (el: HTMLDivElement | null) => {
            if (el) virtualizer.measureElement(el);
        },
        [virtualizer],
    );

    if (clips.length === 0) {
        return (
            <div ref={scrollElement} tabIndex={-1} data-clip-list className="flex w-full flex-1 flex-col items-center justify-center gap-2 p-8 outline-none">
                <p className="text-xs text-muted-foreground/40">{filtered ? t.emptyFiltered : t.emptyRecords}</p>
                {filtered && onClearFilters ? (
                    <Button
                        variant="ghost"
                        size="sm"
                        className="h-6 text-[11px] text-primary hover:bg-primary/10"
                        onClick={onClearFilters}
                    >
                        {t.clearFilters}
                    </Button>
                ) : null}
            </div>
        );
    }

    const virtualItems = virtualizer.getVirtualItems();

    return (
        <div className="relative flex min-h-0 flex-1 flex-col">
            {selectedIds.length > 0 ? (
                <div data-merge-toolbar role="group" aria-label={t.mergeCopy}
                     className="absolute bottom-3 left-1/2 z-10 flex h-10 max-w-[calc(100%_-_24px)] -translate-x-1/2 items-center gap-1.5 rounded-lg border border-foreground/20 bg-popover py-1 pl-3 pr-1 text-popover-foreground shadow-[0_4px_20px_rgb(0_0_0/0.25)] dark:bg-[color-mix(in_oklch,var(--popover),var(--foreground)_12%)]">
                    <span className="mr-1 min-w-20 truncate border-r border-foreground/15 pr-3 text-xs text-foreground/85 tabular-nums" aria-live="polite">{t.selectedClipsCount(selectedIds.length)}</span>
                    <Button size="icon" className="size-7 rounded-md dark:text-background" title={t.mergeCopy} aria-label={t.mergeCopy}
                            disabled={merging} onClick={() => void mergeCopy()}>
                        <Copy className="size-3.5" />
                    </Button>
                    <Button variant="ghost" size="icon" className="size-7 rounded-md text-muted-foreground hover:text-foreground" title={t.cancelMultiSelect} aria-label={t.cancelMultiSelect}
                            onClick={clearSelection}>
                        <X className="size-3.5" />
                    </Button>
                </div>
            ) : null}
            <div ref={scrollElement} tabIndex={-1} data-clip-list className="min-h-0 w-full flex-1 overflow-y-auto outline-none">
                <div className="flex w-full flex-col gap-1.5 px-1.5 pt-1.5 pb-1.5">
                    <div
                        style={{
                            height: virtualizer.getTotalSize(),
                            width: "100%",
                            position: "relative",
                        }}
                    >
                        <div
                            style={{
                                position: "absolute",
                                top: 0,
                                left: 0,
                                width: "100%",
                                transform: `translateY(${virtualItems[0]?.start ?? 0}px)`,
                            }}
                        >
                            {virtualItems.map((virtualRow) => (
                                <div
                                    key={virtualRow.key}
                                    data-index={virtualRow.index}
                                    ref={measureRef}
                                    className="group mb-1.5"
                                    data-selected={virtualRow.index === selectedIndex ? "" : undefined}
                                    onClickCapture={event => selectRow(event, virtualRow.index)}
                                    onMouseDownCapture={event => {
                                        if (event.shiftKey && !(event.target as HTMLElement).closest("[role='dialog'], [role='alertdialog']")) event.preventDefault();
                                    }}
                                >
                                    <ClipCard
                                        clip={clips[virtualRow.index]}
                                        selected={selectedIds.length > 0
                                            ? selectedIds.includes(clips[virtualRow.index].id)
                                            : virtualRow.index === selectedIndex}
                                        mergeSelected={selectedIds.includes(clips[virtualRow.index].id)}
                                        now={now}
                                        groups={groups}
                                        showGroupName={showGroupName}
                                        settings={settings}
                                        onRecopy={onRecopy}
                                        onPinToggle={onPinToggle}
                                        onMoveGroup={onMoveGroup}
                                        onDelete={onDelete}
                                        onExcludeApp={onExcludeApp}
                                    />
                                </div>
                            ))}
                        </div>
                    </div>
                </div>
            </div>
            <Toast message={mergeError} onDismiss={() => setMergeError(null)} />
        </div>
    );
}

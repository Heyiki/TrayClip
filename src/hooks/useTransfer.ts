import { createContext, useCallback, useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import type { ClipListItem } from '@/lib/types';

export const TransferEntry = createContext<((clip?: ClipListItem) => void) | null>(null);
interface Status {
    deviceId: string | null;
    installed: boolean; present: boolean; available: boolean; download: boolean; running: boolean;
    config: { name: string; dir: string; trusted: Record<string, string> };
}
interface Item {
    type: 'progress' | 'done'; name: string; peer: string; sending: boolean;
    size: number; done: number; kind: 'file' | 'text' | 'image';
}
type Event = Item | { type: 'ready'; id: string } | { type: 'peer'; id: string; name: string }
    | { type: 'idle' | 'stopped' } | { type: 'error' | 'received'; message: string };
interface Peer { id: string; name: string; seen: number }

export function useTransfer() {
    const [status, setStatus] = useState<Status>();
    const [id, setId] = useState('');
    const [peers, setPeers] = useState<Peer[]>([]);
    const [current, setCurrent] = useState<Item>();
    const [recent, setRecent] = useState<Item[]>([]);
    const clearSent = () => setRecent(items => items.filter(item => !item.sending));
    const [error, setError] = useState('');
    const [notice, setNotice] = useState<string | null>(null);
    const [pending, setPending] = useState(false);
    const [clip, setClip] = useState<ClipListItem>();
    const [paths, setPaths] = useState<string[]>([]);
    const act = useCallback(async (op: string, fields = {}) => {
        setError('');
        setPending(true);
        try {
            const result = await invoke<Status | null>('transfer_action', { action: { op, ...fields } });
            if (result) {
                setStatus(result);
                if (result.running && result.deviceId) setId(result.deviceId);
                if (!result.running) { setId(''); setPeers([]); setCurrent(undefined); setClip(undefined); setPaths([]); }
                if (!result.installed) setRecent([]);
            }
        } catch (e) { setError(String(e)); }
        finally { setPending(false); }
    }, []);
    useEffect(() => {
        let disposed = false;
        let timer: number | undefined;
        const subscription = listen<Event>('transfer://event', ({ payload: e }) => {
            if (disposed) return;
            switch (e.type) {
                case 'received':
                    setNotice(e.message);
                    window.clearTimeout(timer);
                    timer = window.setTimeout(() => setNotice(null), 4000);
                    break;
                case 'ready': setId(e.id); setPeers([]); break;
                case 'peer': setPeers(old => [...old.filter(p => p.id !== e.id), { ...e, seen: Date.now() }].sort((a,b) => a.id.localeCompare(b.id))); break;
                case 'progress': setError(''); setCurrent(e); break;
                case 'done':
                    setRecent(old => [e, ...old.slice(0, 9)]);
                    if (e.sending) { setClip(undefined); setPaths([]); }
                    break;
                case 'idle': setCurrent(undefined); break;
                case 'error': setError(e.message); break;
                case 'stopped': setId(''); setCurrent(undefined); setPeers([]); setError('stopped'); break;
            }
        });
        void subscription.then(() => { if (!disposed) void act('init'); }).catch(e => setError(String(e)));
        return () => { disposed = true; window.clearTimeout(timer); void subscription.then(fn => fn()); };
    }, [act]);
    useEffect(() => {
        if (!id) return;
        const timer = window.setInterval(() => setPeers(old => old.filter(p => Date.now() - p.seen < 8000)), 2000);
        return () => window.clearInterval(timer);
    }, [id]);
    return { status, id, peers, recent, clearSent, current, error, pending, act, clip, setClip, paths, setPaths, notice, setNotice };
}
export type Transfer = ReturnType<typeof useTransfer>;

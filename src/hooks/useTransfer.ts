import { createContext, useCallback, useEffect, useRef, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { useTranslation } from '@/lib/i18n';

export const TransferEntry = createContext<Transfer | null>(null);
interface Pairing { type: 'pairing'; incoming: boolean; token: string; name: string; id: string }
interface Status {
    version: string | null;
    installedBytes: number; downloadBytes: number | null;
    pairing: Pairing | null;
    deviceId: string | null;
    installed: boolean; present: boolean; available: boolean; download: boolean; running: boolean;
    config: { name: string; dir: string; trusted: Record<string, string> };
}
interface Item {
    type: 'progress' | 'done'; name: string; peer: string; sending: boolean;
    size: number; done: number; kind: 'file' | 'text' | 'image';
}
type Event = Item | Pairing | { type: 'paired' | 'unpaired'; id: string; name: string } | { type: 'ready'; id: string } | { type: 'peer'; id: string; name: string }
    | { type: 'idle' | 'stopped' } | { type: 'error' | 'received'; message: string };
interface Peer { id: string; name: string; seen: number }

export function useTransfer() {
    const { locale } = useTranslation();
    const quick = useRef<{ name: string; sent: boolean } | null>(null);
    const [sending, setSending] = useState(false);
    const [feedback, setFeedback] = useState<{ kind: 'paired' | 'unpaired' | 'sent' | 'failed' | 'received'; text: string }>();
    useEffect(() => {
        if (!feedback) return;
        const timer = window.setTimeout(() => setFeedback(undefined), 4000);
        return () => window.clearTimeout(timer);
    }, [feedback]);
    const finishQuick = useCallback((ok: boolean) => {
        if (!quick.current) return;
        setFeedback({ kind: ok && quick.current.sent ? 'sent' : 'failed', text: quick.current.name });
        quick.current = null;
        setSending(false);
    }, []);
    const [status, setStatus] = useState<Status>();
    const [id, setId] = useState('');
    const [peers, setPeers] = useState<Peer[]>([]);
    const [current, setCurrent] = useState<Item>();
    const [recent, setRecent] = useState<Item[]>([]);
    const clearRecent = (sending: boolean) => setRecent(items => items.filter(item => item.sending !== sending));
    const [pairing, setPairing] = useState<Pairing | null>(null);
    const [error, setError] = useState('');
    const [pending, setPending] = useState(false);
    const [paths, setPaths] = useState<string[]>([]);
    const act = useCallback(async (op: string, fields = {}) => {
        setError('');
        setPending(true);
        try {
            const result = await invoke<Status | null>('transfer_action', { action: { op, ...fields } });
            if (result) {
                setStatus(result);
                setPairing(result.pairing ?? null);
                if (result.running && result.deviceId) setId(result.deviceId);
                if (!result.running) { setId(''); setPeers([]); setCurrent(undefined); finishQuick(false); setPaths([]); }
                if (!result.installed) setRecent([]);
            }
        } catch (e) { setError(String(e)); if (op === 'send') finishQuick(false); }
        finally { setPending(false); }
    }, [finishQuick]);
    const busy = sending || pending || !!current || !!pairing;
    const trusted = status?.config.trusted ?? {};
    const devices = Object.entries(trusted).map(([id, name]) => ({ id, name, online: peers.some(p => p.id === id) }))
        .sort((a, b) => Number(b.online) - Number(a.online) || a.name.localeCompare(b.name));
    const nearby = peers.filter(peer => !trusted[peer.id]);
    const sendClip = (peer: string, clip: number) => {
        if (busy || quick.current || !devices.some(d => d.id === peer && d.online)) return;
        quick.current = { name: trusted[peer], sent: false };
        setSending(true);
        setFeedback(undefined);
        void act('send', { peer, clip, paths: [] });
    };
    useEffect(() => {
        let disposed = false;
        const subscription = listen<Event>('transfer://event', ({ payload: e }) => {
            if (disposed) return;
            switch (e.type) {
                case 'pairing': setError(''); setPairing(e); break;
                case 'paired':
                    setStatus(old => old && ({ ...old, config: { ...old.config, trusted: { ...old.config.trusted, [e.id]: e.name } } }));
                    setFeedback({ kind: 'paired', text: e.name });
                    break;
                case 'unpaired':
                    setStatus(old => {
                        if (!old) return old;
                        const trusted = { ...old.config.trusted };
                        delete trusted[e.id];
                        return { ...old, config: { ...old.config, trusted } };
                    });
                    setFeedback({ kind: 'unpaired', text: e.name });
                    break;
                case 'received': setFeedback({ kind: 'received', text: e.message }); break;
                case 'ready': setId(e.id); setPeers([]); break;
                case 'peer': setPeers(old => [...old.filter(p => p.id !== e.id), { ...e, seen: Date.now() }].sort((a,b) => a.id.localeCompare(b.id))); break;
                case 'progress': setError(''); setCurrent(e); break;
                case 'done':
                    setRecent(old => [e, ...old.slice(0, 9)]);
                    if (e.sending && quick.current) quick.current.sent = true;
                    else if (e.sending) setPaths([]);
                    break;
                case 'idle': finishQuick(true); setPairing(null); setCurrent(undefined); break;
                case 'error': finishQuick(false); setError(e.message); break;
                case 'stopped': finishQuick(false); setId(''); setPairing(null); setCurrent(undefined); setPeers([]); setError('stopped'); break;
            }
        });
        void subscription.then(() => { if (!disposed) void act('init'); }).catch(e => setError(String(e)));
        return () => { disposed = true; void subscription.then(fn => fn()); };
    }, [act, finishQuick]);
    useEffect(() => {
        if (!id) return;
        const timer = window.setInterval(() => setPeers(old => old.filter(p => Date.now() - p.seen < 8000)), 2000);
        return () => window.clearInterval(timer);
    }, [id]);
    const en = locale === 'en';
    const name = feedback?.text;
    const notice = feedback?.kind === 'paired' ? (en ? `Paired with ${name}` : `已与 ${name} 配对`)
        : feedback?.kind === 'unpaired' ? (en ? `Unpaired from ${name}` : `已与 ${name} 解除配对`)
            : feedback?.kind === 'sent' ? (en ? `Sent to ${name}` : `已发送到 ${name}`)
                : feedback?.kind === 'failed' ? (en ? `Could not send to ${name}. Check Transfer for details.` : `发送到 ${name} 失败，请在互传页查看详情`)
                    : name ?? null;
    return { status, id, devices, nearby, recent, clearRecent, pairing, current, error, pending, busy, act, sendClip, paths, setPaths,
        notice, dismissNotice: () => setFeedback(undefined) };
}
export type Transfer = ReturnType<typeof useTransfer>;

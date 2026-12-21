import { McpSettings, useMcpSettings } from './McpSettings';
import { useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { useTranslation } from '@/lib/i18n';
import type { useOcrPlugin } from '@/hooks/useOcrPlugin';
import type { Transfer } from '@/hooks/useTransfer';
import { Button } from './ui/button';

interface Update { plugin: 'ocr' | 'transfer'; version: string }

export function PluginUpdates({ ocr, transfer, children }: { children: React.ReactNode; ocr: ReturnType<typeof useOcrPlugin>; transfer?: Transfer }) {
    const { locale } = useTranslation();
    const en = locale === 'en';
    const [updates, setUpdates] = useState<Update[]>();
    const [busy, setBusy] = useState<string>();
    const [error, setError] = useState('');
    const installed = { ocr: ocr.status?.engine_ready, transfer: transfer?.status?.installed };
    const available = updates?.filter(item => installed[item.plugin]);
    const mcp = useMcpSettings();

    async function run(item?: Update) {
        setBusy(item?.plugin ?? 'check');
        setError('');
        try {
            if (item) {
                await invoke('update_plugin', { ...item });
                if (item.plugin === 'ocr') await ocr.refresh();
                else await transfer?.act('init');
                setUpdates(old => old?.filter(x => x.plugin !== item.plugin));
            } else {
                setUpdates(undefined);
                const [results] = await Promise.all([
                    installed.ocr || installed.transfer ? invoke<Update[]>('check_plugin_updates') : Promise.resolve([]),
                    mcp.status?.version ? mcp.act('check') : Promise.resolve(),
                ]);
                setUpdates(results);
            }
        } catch (e) {
            setError(String(e));
        } finally { setBusy(undefined); }
    }
    return <><section className="space-y-1 text-xs">
        <div className="flex items-center justify-between gap-2">
            <span className="text-muted-foreground">{available?.length === 0 && !mcp.error && !mcp.status?.available && !mcp.busy
                ? (en ? 'OCR / LAN / MCP: up to date' : '已安装插件暂无更新')
                : (en ? 'OCR / LAN / MCP' : 'OCR / 互传 / MCP')}</span>
            <Button size="sm" variant="outline" disabled={!!busy || mcp.busy} onClick={() => void run()}>
                {busy === 'check' ? (en ? 'Checking…' : '检查中…') : (en ? 'Check for updates' : '检查更新')}
            </Button>
        </div>
        {available?.map(item => {
            const isOcr = item.plugin === 'ocr';
            const running = !isOcr && transfer?.status?.running;
            return <div key={item.plugin} className="flex items-center justify-between gap-2">
                <span>{isOcr ? 'OCR' : en ? 'LAN transfer' : '局域网互传'} · v{isOcr ? ocr.status?.engine_version : transfer?.status?.version} → v{item.version}</span>
                {running ? <span>{en ? 'Turn off transfer first' : '请先关闭互传'}</span> :
                    <Button size="sm" disabled={!!busy || (!isOcr && transfer?.busy)} onClick={() => void run(item)}>
                        {busy === item.plugin ? (en ? 'Updating…' : '更新中…') : (en ? 'Update' : '更新')}
                    </Button>}
            </div>;
        })}
        {error && <p role="alert" className="break-all text-destructive">{en ? 'Plugin update failed: ' : '插件更新失败：'}{error}</p>}
    </section>{children}<McpSettings mcp={mcp} /></>;
}

import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Plug } from 'lucide-react';
import { useTranslation } from '@/lib/i18n';
import { Button } from './ui/button';
import { Switch } from './ui/switch';

const permissions = [
    ['history', '读取分组历史', 'Read shared history'],
    ['create_clip', '新增记录', 'Create clips'],
    ['move_clip', '移动记录', 'Move clips'],
    ['pin_clip', '修改置顶', 'Pin or unpin'],
    ['get_clipboard', '读取系统剪贴板', 'Read clipboard'],
    ['set_clipboard', '写入系统剪贴板', 'Write clipboard'],
] as const;
type Access = { enabled: boolean; groups: number[] } & Record<typeof permissions[number][0], boolean>;

function usable(a: Access) {
    return a.get_clipboard || a.set_clipboard || (a.groups.length > 0 && (a.history || a.create_clip || a.move_clip || a.pin_clip));
}

interface Status {
    version: string | null;
    available: string | null;
    present: boolean;
    groups: { id: number; name: string }[];
    access: Access;
    config: object | null;
}

export function McpSettings() {
    const { locale } = useTranslation();
    const l = (zh: string, en: string) => locale === 'en' ? en : zh;
    const [status, setStatus] = useState<Status>();
    const [busy, setBusy] = useState(false);
    const [message, setMessage] = useState('');
    const [error, setError] = useState('');
    const [config, setConfig] = useState<object | null>(null);
    const [confirmRotate, setConfirmRotate] = useState(false);
    const selected = status?.access.groups ?? [];
    const enabled = !!status?.access.enabled;
    async function act(op: string, fields = {}) {
        setBusy(true);
        setError('');
        setMessage('');
        try {
            const next = await invoke<Status>('mcp_action', { action: { op, ...fields } });
            if (next.config || !next.version) setConfig(next.config);
            setStatus({ ...next, config: null });
            setConfirmRotate(false);
            if (op === 'check' && !next.available) setMessage(next.version ? l('已是最新兼容版本', 'Up to date') : l('暂无兼容版本', 'No compatible release'));
        } catch (e) {
            setError(String(e));
            if (op !== 'status') setStatus(await invoke<Status>('mcp_action', { action: { op: 'status' } }).catch(() => undefined));
        } finally { setBusy(false); }
    }
    useEffect(() => { void act('status'); }, []);
    function configure(changes: Partial<Access>) {
        if (!status) return;
        const access = { ...status.access, ...changes };
        if (!usable(access)) access.enabled = false;
        void act('configure', { access });
    }
    const title = l('MCP 服务', 'MCP server');
    return <section className="space-y-2 pt-3 text-xs">
        <div className="flex items-center gap-2">
            <Plug className="size-4" /><strong className="flex-1">{title}</strong>
            {status && <span className="text-muted-foreground">{status.version ? `v${status.version}` : status.present ? l('需修复', 'Repair needed') : l('未安装', 'Not installed')}</span>}
            {status?.version && <Switch aria-label={title} checked={enabled} disabled={busy || (!enabled && !usable(status.access))} onCheckedChange={value => configure({ enabled: value })} />}
        </div>
        <p className="text-muted-foreground">{l('本机 AI 客户端可按授权处理文本，并可能将内容发送给云端模型。', 'Local AI clients can use permitted text and may send it to cloud models.')}</p>
        {status?.version && <>
            <p>{l('选择权限后开启。退出时清除授权，Token 保留。', 'Choose permissions before enabling. Quitting clears permissions but keeps the token.')}</p>
            <div className="grid grid-cols-2 gap-2">{permissions.map(([key, zh, en]) =>
                <label key={key} className="flex items-center gap-1">
                    <input type="checkbox" checked={status.access[key]} disabled={busy} onChange={e => configure({ [key]: e.target.checked })}/>
                    {l(zh, en)}
                </label>)}</div>
            <p className="text-muted-foreground">{l('系统剪贴板独立于分组，可能含密码或验证码。写入会覆盖当前内容。', 'System clipboard access ignores groups and may expose passwords or codes. Writing replaces its contents.')}</p>
            <strong>{l('历史记录授权分组', 'Shared history groups')}</strong>
            {!status.groups.length && <p className="text-muted-foreground">{l('使用历史记录权限前请先创建分组。', 'Create a group to use history permissions.')}</p>}
            <div className="flex flex-wrap gap-2">{status.groups.map(({id, name}) => <label key={id} className="flex max-w-full items-center gap-1">
                <input type="checkbox" checked={selected.includes(id)} disabled={busy} onChange={e => {
                    const ids = e.target.checked ? [...selected, id] : selected.filter(other => other !== id);
                    configure({ groups: ids });
                }}/><span className="truncate">{name}</span>
            </label>)}</div>
            <div className="flex flex-wrap items-center gap-2">
                {confirmRotate ? <>
                    <p className="w-full text-destructive">{l('旧 Token 将立即失效，所有客户端都需更新配置并重启连接。', 'This revokes the old token immediately. Update and reconnect all clients.')}</p>
                    <Button size="sm" disabled={busy} onClick={() => act('rotate')}>{l('确认刷新', 'Rotate now')}</Button>
                    <Button size="sm" variant="ghost" disabled={busy} onClick={() => setConfirmRotate(false)}>{l('取消', 'Cancel')}</Button>
                </> : <Button size="sm" variant="outline" disabled={busy} onClick={() => setConfirmRotate(true)}>
                    {l('刷新 Token', 'Rotate token')}
                </Button>}
                {config && !confirmRotate && <Button size="sm" disabled={busy} onClick={async () => {
                    try {
                        await navigator.clipboard.writeText(JSON.stringify(config, null, 2));
                        setMessage(l('已复制 stdio 配置，请粘贴到 MCP 客户端。', 'Paste the copied stdio configuration into your MCP client.'));
                    } catch (e) { setError(String(e)); }
                }}>{l('复制客户端配置', 'Copy client config')}</Button>}
            </div>
            <p className="text-muted-foreground">{config
                ? l('Token 已自动生成。请在离开此页前复制并妥善保管。', 'Token generated. Copy the config before leaving this page. Keep its token private.')
                : l('Token 已设置。若配置丢失，请刷新 Token。', 'Token set. Rotate it if you lose the config.')}</p>
        </>}
        <div className="flex flex-wrap gap-2">
            {!enabled && (status?.available ? <Button size="sm" disabled={busy} onClick={() => act('install', {version: status.available})}>
                    {status.version ? l('更新', 'Update') : l('安装', 'Install')} v{status.available}</Button> :
                <Button size="sm" variant="outline" disabled={busy} onClick={() => act(status ? 'check' : 'status')}>{!status ? l('重试', 'Retry') : status.version ? l('检查 MCP 更新', 'Check MCP updates') : l('获取可用版本', 'Find release')}</Button>)}
            {!enabled && status?.present && <Button size="sm" variant="ghost" disabled={busy} onClick={() => act('uninstall')}>{l('卸载', 'Uninstall')}</Button>}
        </div>
        {enabled && <p className="text-muted-foreground">{l('更新或卸载前请关闭服务并断开客户端。', 'Turn off and disconnect clients before updating or uninstalling.')}</p>}
        {(busy || message) && <p role="status">{busy ? l('处理中…', 'Working…') : message}</p>}
        {error && <p role="alert" className="break-all text-destructive">{error}</p>}
    </section>;
}

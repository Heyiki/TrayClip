import { useEffect, useState } from 'react';
import { invoke } from '@tauri-apps/api/core';
import { Plug } from 'lucide-react';
import { useTranslation } from '@/lib/i18n';
import { Button } from './ui/button';
import { Switch } from './ui/switch';

const sections = [
    ['历史记录', 'History', [
        ['history', '读取历史记录', 'Read history'],
        ['get_stats', '查看统计', 'Read stats'],
        ['create_clip', '新增记录', 'Create clips'],
        ['update_clip', '编辑纯文本', 'Edit plain text'],
        ['move_clip', '移动记录', 'Move clips'],
        ['pin_clip', '修改置顶', 'Pin or unpin'],
    ]],
    ['分组', 'Groups', [
        ['create_group', '创建分组', 'Create groups'],
        ['rename_group', '重命名分组', 'Rename groups'],
    ]],
    ['系统剪贴板', 'System clipboard', [
        ['get_clipboard', '读取系统剪贴板', 'Read clipboard'],
        ['set_clipboard', '写入系统剪贴板', 'Write clipboard'],
        ['get_clipboard_image', '读取剪贴板图片', 'Read clipboard image'],
    ]],
    ['图片与 OCR', 'Images and OCR', [
        ['get_clip_image', '读取历史图片', 'Read saved images'],
        ['ocr_image', '识别历史图片', 'Run offline OCR'],
    ]],
    ['删除 · 每次确认', 'Delete · confirm each time', [
        ['delete_clip', '删除单条记录', 'Delete a clip'],
        ['delete_group', '删除分组', 'Delete a group'],
    ]],
] as const;
const permissions = sections.flatMap(([, , items]) => [...items]);
const legacyTools = new Set(['history','create_clip','move_clip','pin_clip','get_clipboard','set_clipboard']);
type Access = { enabled: boolean; remember: boolean; auto_start: boolean } & Record<typeof permissions[number][0], boolean>;

const readKeys = ['history', 'get_stats', 'get_clipboard', 'get_clipboard_image', 'get_clip_image', 'ocr_image'];
const writeKeys = [...readKeys, 'set_clipboard', 'create_clip', 'update_clip', 'move_clip', 'pin_clip', 'create_group', 'rename_group'];

interface Status {
    version: string | null;
    available: string | null;
    present: boolean;
    access: Access;
    config: object | null;
}

export function useMcpSettings() {
    const { locale } = useTranslation();
    const l = (zh: string, en: string) => locale === 'en' ? en : zh;
    const [status, setStatus] = useState<Status>();
    const [busy, setBusy] = useState(false);
    const [message, setMessage] = useState('');
    const [error, setError] = useState('');
    const [config, setConfig] = useState<object | null>(null);
    const [confirmRotate, setConfirmRotate] = useState(false);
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
    useEffect(() => {
        void act('status');
    }, []);
    return { status, busy, config, confirmRotate, setConfirmRotate, act, enabled, l, message, error, setMessage, setError };
}

export function McpSettings({ mcp }: { mcp: ReturnType<typeof useMcpSettings> }) {
    const { status, busy, config, confirmRotate, setConfirmRotate, act, enabled, l, message, error, setMessage, setError } = mcp;
    const legacy = status?.version?.startsWith('0.1.');
    const [custom, setCustom] = useState(false);
    const available = permissions.filter(([key]) => !legacy || legacyTools.has(key));
    const presets = [
        [l('只读模式（推荐）', 'Read only (recommended)'), readKeys],
        [l('读写模式', 'Read and write'), writeKeys],
        [l('完全访问', 'Full access'), permissions.map(([key]) => key)],
    ] as const;
    const matches = presets.findIndex(([, keys]) => available.every(([key]) => status?.access[key] === keys.includes(key)));
    const mode = custom ? -1 : matches >= 0 ? matches : available.some(([key]) => status?.access[key]) ? -1 : '';
    function grants(keys: readonly string[]) {
        return Object.fromEntries(permissions.map(([key]) => [key, (!legacy || legacyTools.has(key)) && keys.includes(key)]));
    }
    function toolCount(a: Access) {
        return available.reduce((sum, [key]) => sum + (a[key] ? key === 'history' ? 5 : 1 : 0), 0);
    }
    function configure(changes: Partial<Access>) {
        if (!status) return;
        const access = { ...status.access, ...changes };
        if (!access.remember) access.auto_start = false;
        if (!toolCount(access)) access.enabled = false;
        void act('configure', { access });
    }
    const title = l('MCP 服务', 'MCP server');
    return <section className="space-y-2 pt-3 text-xs">
        <div className="flex items-center gap-2">
            <Plug className="size-4" /><strong className="flex-1">{title}</strong>
            {status && <span className="text-muted-foreground">{status.version ? `v${status.version}` : status.present ? l('需修复', 'Repair needed') : l('未安装', 'Not installed')}</span>}
            {status?.version && <Switch aria-label={title} checked={enabled} disabled={busy || (!enabled && !toolCount(status.access))} onCheckedChange={value => configure({ enabled: value })} />}
        </div>
        <p className="text-muted-foreground">{l('本机 AI 客户端可按授权处理文本和图片，并可能将内容发送给云端模型。', 'Local AI clients can use permitted text and images and may send it to cloud models.')}</p>
        {status?.version && <>
            <div className="flex flex-wrap gap-2">
                <label><input type="checkbox" disabled={busy} checked={status.access.remember} onChange={e => configure({remember:e.target.checked})}/> {l('记住授权', 'Remember permissions')}</label>
                <label><input type="checkbox" disabled={busy || !status.access.remember} checked={status.access.auto_start} onChange={e => configure({auto_start:e.target.checked})}/> {l('启动时开启', 'Start with TrayClip')}</label>
            </div>
            {legacy && <p>{l('更新到 MCP v0.2.0 可使用更多工具。','Update to MCP v0.2.0 for more tools.')}</p>}
            <div className="flex flex-wrap items-center justify-between gap-2">
                <label className="flex min-w-0 items-center gap-2">{l('访问权限', 'Access')}
                    <select className="min-w-0 rounded border bg-background p-1" disabled={busy} value={mode} onChange={e => {
                        const index = Number(e.target.value);
                        setCustom(index === -1);
                        if (index !== -1) configure(grants(presets[index][1]));
                    }}>
                        <option value="" disabled>{l('选择权限', 'Choose permissions')}</option>
                        {presets.map(([label], i) => legacy && i === 2 ? null : <option value={i} key={label}>{label}</option>)}
                        <option value={-1}>{l('自定义', 'Custom')}</option>
                    </select>
                </label>
                <Button variant="ghost" size="sm" disabled={busy} onClick={() => {
                    setCustom(false);
                    configure({...grants([]), enabled:false, remember:false});
                }}>{l('撤销全部授权','Revoke all')}</Button>
            </div>
            <p className="text-muted-foreground">{l('已授权工具', 'Granted tools')}：{toolCount(status.access)} / {legacy ? 10 : 19}</p>
            <p>{l('历史操作适用于所有分组（含新建分组）和未分组记录。删除时仍需本机确认。', 'History permissions cover all current and future groups and ungrouped clips. Deletion requires local confirmation.')}</p>
            {mode === -1 && sections.map(([zh, en, options]) => {
                const items = options.filter(([key]) => !legacy || legacyTools.has(key));
                return items.length > 0 && <fieldset key={en} className="grid grid-cols-2 gap-2">
                    <legend className="mb-1 text-muted-foreground">{l(zh,en)}</legend>
                    {items.map(([key, label, english]) => <label key={key} className="flex items-center gap-1">
                        <input type="checkbox" checked={status.access[key]} disabled={busy} onChange={e => { setCustom(true); configure({ [key]: e.target.checked }); }}/>
                        {l(label, english)}
                    </label>)}
                </fieldset>;
            })}
            <p className="text-muted-foreground">{l('预设模式均可读取系统剪贴板，读写及完全访问还可覆盖当前内容。可在自定义中单独关闭。', 'Presets read the system clipboard. Read and write and Full access can also replace it. Use Custom to disable individual permissions.')}</p>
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
            {enabled && status?.available && <span>MCP v{status.available} · {l('请先关闭服务', 'Turn off to update')}</span>}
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

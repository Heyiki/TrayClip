import { useEffect, useState } from 'react';
import { ArrowLeft, ArrowLeftRight, FileUp, Monitor } from 'lucide-react';
import { formatBytes } from './OcrDialog';
import { open } from '@tauri-apps/plugin-dialog';
import { getCurrentWebview } from '@tauri-apps/api/webview';
import type { Transfer } from '@/hooks/useTransfer';
import { useTranslation } from '@/lib/i18n';
import { Button } from './ui/button';
import { Switch } from './ui/switch';
import { AlertDialog, AlertDialogContent, AlertDialogTitle, AlertDialogDescription, AlertDialogCancel, AlertDialogAction, AlertDialogFooter } from './ui/alert-dialog';
import { Input } from './ui/input';

const fingerprint = (id: string) => id.slice(0, 16).toUpperCase().match(/.{4}/g)?.join(' ');
const row = 'flex items-center justify-between gap-2 py-1.5';
const hint = 'text-xs leading-5 text-muted-foreground';
function useLabel() {
    const { locale } = useTranslation();
    return (zh: string, en: string) => locale === 'en' ? en : zh;
}
export function PairingDialog({ transfer }: { transfer: Transfer }) {
    const l = useLabel();
    const { pairing, act, pending } = transfer;
    if (!pairing) return null;
    const { token, incoming, name } = pairing;
    const respond = (accept: boolean) => incoming ? act('respond', { token, accept }) : act('cancel');
    return <AlertDialog open onOpenChange={open => { if (!open && !pending) void respond(false); }}>
        <AlertDialogContent className="max-w-[320px]">
            <AlertDialogTitle className="break-words text-sm">{incoming ? l('配对请求', 'Pairing request') : l('等待对方确认', 'Waiting for approval')} · <bdi>{name}</bdi></AlertDialogTitle>
            <div className="text-center font-mono text-2xl tracking-widest">{fingerprint(token.slice(0, 8))}</div>
            <AlertDialogDescription className="text-xs">
                {incoming ? l('请核对两台电脑的配对码。接受后，将自动接收对方发送的内容。', 'Check that both codes match. Once paired, items from this device are accepted automatically.') : l('请在另一台电脑上核对配对码并接受请求。', 'Check this code and accept on the other computer.')}
                {l('请求 60 秒内有效。', ' Expires in 60 seconds.')}
            </AlertDialogDescription>
            <AlertDialogFooter>
                <AlertDialogCancel disabled={pending}>{incoming ? l('拒绝','Decline') : l('取消','Cancel')}</AlertDialogCancel>
                {incoming && <AlertDialogAction disabled={pending} onClick={e => { e.preventDefault(); void respond(true); }}>{l('配对码一致，接受','Codes match, accept')}</AlertDialogAction>}
            </AlertDialogFooter>
        </AlertDialogContent>
    </AlertDialog>;
}
function Alert({ error }: { error: string }) {
    const l = useLabel();
    if (!error) return null;
    const messages = new Map([
        ['stopped', l('互传已停止，请检查 UDP 43862 端口后重新开启。', 'Engine stopped. Check UDP port 43862 and enable again.')],
        ['pair_rejected', l('对方已拒绝配对请求。', 'Pairing declined.')],
        ['pair_disconnected', l('配对已取消或连接已断开。', 'Pairing canceled or disconnected.')],
        ['pair_timeout', l('配对请求已过期，请重试。', 'Pairing timed out. Try again.')],
        ['pair_save_failed', l('配对未能保存，请重试。', 'Could not save pairing. Try again.')],
        ['pair_incompatible', l('请在两台电脑上更新互传扩展。', 'Update the extension on both computers.')],
        ['Busy', l('设备正忙，请稍后重试。', 'Device busy. Try again shortly.')],
        ['Offline', l('设备已离线。', 'Device offline.')],
        ['peer_unpaired', l('对方尚未配对本机。请让对方发起配对，或解除后重新配对。', 'Ask the other computer to pair, or forget it and pair again.')],
        ['Unpaired device', l('已拒绝未配对设备的发送请求。请核对设备码后再配对。', 'Unpaired device rejected. Verify its code before pairing.')],
        ['peer_import_failed', l('对方未能确认写入剪贴板历史，请查看对方互传页的错误。', 'Clipboard import was not confirmed. Check Transfer on the other computer.')],
        ['peer_save_failed', l('对方无法保存文件，请检查接收目录权限和可用空间。', 'The receiver could not save the file. Check folder permissions and free space.')],
        ['failed to fill whole buffer', l('连接提前断开。请确认双方均已配对，并检查对方互传页的提示。', 'Connection closed early. Check pairing and the other device’s Transfer panel.')],
    ]);
    return <p role="alert" className="break-words text-xs text-destructive">{messages.get(error) ?? error}</p>;
}
export function TransferSettings({ transfer }: { transfer: Transfer }) {
    const l = useLabel();
    const { status, id, pending, current, act, error } = transfer;
    const [remove, setRemove] = useState(false);
    const [name, setName] = useState(status?.config.name ?? '');
    useEffect(() => setName(status?.config.name ?? ''), [status?.config.name]);
    const title = l('局域网互传', 'LAN transfer');
    if (!status) return <Alert error={error} />;
    const { config } = status;
    return <section className="space-y-1 pt-2 text-xs">
        <div className={row}><ArrowLeftRight className="size-4" /><strong className="flex-1">{title}</strong>
            <span className={hint}>{status.installed ? l('已安装', 'Installed') : !status.available ? l('不可用', 'Unavailable') : status.present ? l('需更新', 'Update required') : l('未安装', 'Not installed')}</span>
            {status.installed && <Switch aria-label={title} disabled={pending} checked={!!id} onCheckedChange={enabled => act('enable', { enabled })} />}
        </div>
        <p className={hint}>{l('在两台电脑间手动发送剪贴板内容、图片和文件。', 'Send clips, images and files between computers.')}</p>
        {status.version && <p className={hint}>{status.installed ? l('当前版本', 'Installed version') : l('可用版本', 'Available version')} · v{status.version}</p>}
        {status.installedBytes > 0 && <p className={hint}>{l('占用空间', 'Installed size')} · {formatBytes(status.installedBytes)}</p>}
        {!status.installed ? <>
            {!!status.downloadBytes && <p className={hint}>{l('插件大小', 'Plugin size')} · {formatBytes(status.downloadBytes)}</p>}
            {!status.available ? <p className={hint}>{l('此版本未配置互传引擎。', 'No engine configured for this build.')}</p> :
                <div className="flex gap-2">
                    {status.download && <Button size="sm" disabled={pending} onClick={() => act('install')}>{pending ? '…' : status.present ? l('更新插件', 'Update plugin') : l('安装插件', 'Install')}</Button>}
                    <Button variant="outline" size="sm" disabled={pending} onClick={async () => {
                        const source = await open({ multiple: false });
                        if (source) void act('install', { source });
                    }}>{l('本地导入', 'Import')}</Button>
                </div>}
        </> : <>
            <label className={hint} htmlFor="transfer-name">{l('设备名称', 'Device name')}</label>
            <div className={row}>
                <Input id="transfer-name" maxLength={32} value={name} onChange={e => setName(e.target.value)} />
                <Button size="sm" variant="outline" disabled={pending || !!current || !name.trim() || name === config.name}
                        onClick={() => act('configure', { name, dir: config.dir })}>{l('保存', 'Save')}</Button>
            </div>
            <div className={row}>
                <span className="min-w-0 truncate" title={config.dir}>{config.dir}</span>
                <Button size="sm" variant="outline" disabled={pending || !!current} onClick={async () => {
                    const dir = await open({ directory: true });
                    if (dir) void act('configure', { name: config.name, dir });
                }}>{l('接收目录', 'Save to')}</Button>
            </div>
            <p className={hint}>{l('配对后自动接收。文件保存到上方目录，文本和截图加入历史。', 'Paired devices can send files to this folder and clips to history automatically.')}</p>
        </>}
        {status.present && <div className={row}>
            {remove && <span>{l('同时清除配对？已接收文件会保留。', 'Remove pairing data too? Received files stay.')}</span>}
            <Button variant="ghost" size="sm" className="text-destructive" disabled={pending || !!current} onClick={() => {
                if (remove) void act('uninstall'); setRemove(!remove);
            }}>{remove ? l('确认卸载', 'Confirm') : l('卸载插件', 'Uninstall')}</Button>
            {remove && <Button variant="ghost" size="sm" onClick={() => setRemove(false)}>{l('取消','Cancel')}</Button>}
        </div>}
        <Alert error={error} />
    </section>;
}

export function TransferPanel({ transfer, back }: { transfer: Transfer; back: () => void }) {
    const l = useLabel();
    const { status, id, devices, nearby, current, busy, recent, act, error, paths, setPaths } = transfer;
    useEffect(() => {
        if (busy) return;
        const sub = getCurrentWebview().onDragDropEvent(({ payload }) => {
            if (payload.type === 'drop') { setPaths(payload.paths); }
        });
        return () => { void sub.then(unlisten => unlisten()); };
    }, [busy, setPaths]);
    const trusted = status?.config.trusted ?? {};
    const label = (item: Transfer['recent'][number]) => item.kind === 'file' ? item.name : item.kind === 'image' ? l('图片', 'Image') : l('文本', 'Text');
    return <section className="min-h-0 flex-1 space-y-3 overflow-auto px-4 py-2 text-xs">
        <div className={row}>
            <Button size="icon" variant="ghost" className="size-7" aria-label={l('返回','Back')} onClick={back}><ArrowLeft /></Button>
            <strong className="min-w-0 flex-1 truncate">{status?.config.name}</strong>
            <code title={id}>{fingerprint(id)}</code>
        </div>
        <Alert error={error} />
        {id && <>
            {current ? <div className="rounded-md bg-muted p-3">
                <div className={row}><span className="truncate">{current.sending ? '↑' : '↓'} {label(current)}</span>
                    <Button size="sm" variant="outline" onClick={() => act('cancel')}>{l('取消', 'Cancel')}</Button></div>
                <progress className="w-full accent-primary" value={current.done} max={current.size || 1} />
                {Math.floor(current.done * 100 / (current.size || 1))}% · {(current.size / 1048576).toFixed(2)} MiB
            </div> : <button disabled={busy} className="flex w-full items-center justify-center gap-2 rounded-lg border border-dashed p-4 hover:bg-muted" onClick={async () => {
                const selected = await open({ multiple: true });
                if (selected) { setPaths(selected); }
            }}><FileUp className="size-4 shrink-0" /><span className="truncate" title={paths.join('\n')}>
        {paths.length ? `${paths.length} · ${paths[0].split(/[\\/]/).pop()}` : l('拖入或点击选择文件', 'Drop files here or choose files')}
      </span></button>}
            {!!devices.length && <div>
                <strong>{l('已配对设备', 'Paired devices')}</strong>
                {devices.map(({ id: peer, name, online }) => <div key={peer} className={row}>
                    <Monitor className="size-4 shrink-0 text-muted-foreground" />
                    <div className="min-w-0 flex-1">
                        <div className="flex items-center gap-2"><span className="truncate" title={name}>{name}</span>
                            <span className={online ? 'shrink-0 text-emerald-600 dark:text-emerald-400' : 'shrink-0 text-muted-foreground'}>{online ? l('在线', 'Online') : l('离线', 'Offline')}</span>
                        </div>
                        <code className="text-muted-foreground">{fingerprint(peer)}</code>
                    </div>
                    <Button size="sm" variant="ghost" disabled={busy} onClick={() => act('forget', { id: peer })}>{l('解除','Forget')}</Button>
                    <Button size="sm" disabled={busy || !online || !paths.length} onClick={() => act('send', { peer, paths })}>{l('发送','Send')}</Button>
                </div>)}
            </div>}
            <div className={devices.length ? 'border-t pt-3' : ''}>
                <strong>{l('附近设备', 'Nearby devices')}</strong>
                {nearby.length ? <p className={hint}>{l('点击「配对」，在另一台电脑上核对配对码并接受。', 'Click Pair, then verify the code and accept on the other computer.')}</p>
                    : <p className={hint}>{l('正在查找设备…请在同一局域网的另一台电脑上开启互传。', 'Searching… Enable transfer on another computer on this LAN.')}</p>}
                {nearby.map(({ id: peer, name }) => <div key={peer} className={row}>
                    <Monitor className="size-4 shrink-0 text-muted-foreground" />
                    <div className="min-w-0 flex-1"><div className="truncate" title={name}>{name}</div>
                        <code className="text-muted-foreground">{fingerprint(peer)}</code></div>
                    <Button size="sm" variant="outline" disabled={busy} onClick={() => act('pair', { id: peer })}>{l('配对','Pair')}</Button>
                </div>)}
            </div>
            {!!recent.length && <div className="flex items-center justify-between">
                <strong>{l('本次传输记录','This session')}</strong>
                <div className="flex flex-wrap justify-end">
                    {[true, false].map(sending => recent.some(item => item.sending === sending) && (
                        <Button key={String(sending)} variant="ghost" size="sm" className="h-6 px-1 text-xs text-muted-foreground" onClick={() => transfer.clearRecent(sending)}>
                            {sending ? l('清空发送记录', 'Clear sent') : l('清空接收记录', 'Clear received')}
                        </Button>
                    ))}
                </div>
            </div>}
            {recent.map((item,i) => <div key={i} className="truncate">{item.sending ? '↑' : '↓'} {trusted[item.peer]} · {label(item)} ✓</div>)}
        </>}
    </section>;
}

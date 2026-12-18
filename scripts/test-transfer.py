"""Exercise two debug helpers on loopback only; no real clipboard or LAN activity."""
from pathlib import Path
from contextlib import ExitStack
import json
import queue
import socket
import subprocess
import tempfile
import threading

root = Path(__file__).resolve().parents[1] / 'src-tauri/transfer-engine'
subprocess.run(['cargo', 'build', '--locked'], cwd=root, check=True)
exe = (root / 'target/debug/trayclip-transfer').resolve()
if not exe.exists():
    exe = exe.with_suffix('.exe')


class Device:
    def __init__(self, path, peer=None, destination=None, sessions=None, pending=None):
        self.path = path
        self.p = subprocess.Popen([exe, '--loopback-test'], cwd=path, stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, text=True, encoding='utf-8')
        children.callback(self.close)
        self.events = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()
        self.write(name=path.name, dir=str(destination or path), trusted={peer: 'peer'} if peer else {},
                   sessions=sessions or {}, pending=pending or {})
        self.ready = self.wait('ready')
        self.id = self.ready['id']

    def read(self):
        for line in self.p.stdout:
            self.events.put(json.loads(line))

    def write(self, **data):
        self.p.stdin.write(json.dumps(data) + '\n')
        self.p.stdin.flush()

    def wait(self, kind):
        while True:
            event = self.events.get(timeout=10)
            if event['type'] == kind:
                return event
            assert event['type'] != 'error', event

    def discover(self, other):
        data = dict(trayclip_v1=other.id, name='peer', port=other.ready['port'], unpair=True)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as sock:
            sock.sendto(json.dumps(data).encode(), ('127.0.0.1', self.ready['udp']))
        assert self.wait('peer')['id'] == other.id

    def close(self):
        self.p.stdin.close()
        assert self.p.wait(timeout=5) == 0


with tempfile.TemporaryDirectory(dir=root / 'target') as d, ExitStack() as children:
    a, b = Path(d)/'a', Path(d)/'b'
    a.mkdir()
    b.mkdir()
    receiver = Device(b)
    sender = Device(a, receiver.id)
    sender.discover(receiver)
    sender.write(op='send', peer=receiver.id, paths=[], text='拒绝', image=False)
    reason = sender.wait('error')['message']
    assert reason == 'peer_unpaired', reason
    assert receiver.wait('error')['message'] == 'Unpaired device'
    sender.wait('idle')
    receiver.wait('idle')
    sender.close()
    sender = Device(a)
    sender.discover(receiver)
    receiver.discover(sender)
    sender.write(op='pair', peer=receiver.id)
    canceled = receiver.wait('pairing')
    sender.wait('pairing')
    sender.write(op='cancel')
    sender.wait('error')
    sender.wait('idle')
    receiver.write(op='respond', token=canceled['token'], accept=True)
    receiver.wait('error')
    receiver.wait('idle')
    receiver.write(op='send', peer=sender.id, paths=[], text='未配对', image=False)
    assert receiver.wait('error')['message'] == 'Unpaired device'
    for accept in [False, True]:
        sender.write(op='pair', peer=receiver.id)
        request = receiver.wait('pairing')
        outgoing = sender.wait('pairing')
        assert request['incoming'] and not outgoing['incoming']
        assert request['token'] == outgoing['token']
        if accept:
            receiver.write(op='respond', token=old_token, accept=False)
        receiver.write(op='respond', token=request['token'], accept=accept)
        if not accept:
            old_token = request['token']
            assert sender.wait('error')['message'] == 'pair_rejected'
        else:
            for device, other in [(receiver, sender), (sender, receiver)]:
                stored = device.wait('store')
                assert stored['id'] == other.id and stored['token'] == request['token']
                device.write(op='ack', ok=True)
                assert device.wait('paired')['id'] == other.id
        sender.wait('idle')
        receiver.wait('idle')
        if not accept:
            sender.write(op='send', peer=receiver.id, paths=[], text='拒绝', image=False)
            assert sender.wait('error')['message'] == 'Unpaired device'
    sender.write(op='send', peer=receiver.id, paths=[], text='49.118.138.30', image=False)
    receiver.wait('clip')
    receiver.write(op='ack', ok=False)
    reason = sender.wait('error')['message']
    assert reason == 'peer_import_failed', reason
    receiver.wait('error')
    sender.wait('idle')
    receiver.wait('idle')
    for src, dst, text, image in [(sender, receiver, '测试\n' * 50000, False), (receiver, sender, None, True)]:
        png = root.parent / 'icons/128x128.png'
        src.write(op='send', peer=dst.id, paths=[str(png)] if image else [], text=text, image=image)
        item = dst.wait('clip')
        assert (dst.path / item['path']).read_bytes() == (png.read_bytes() if image else text.encode())
        dst.write(op='ack', ok=True)
        src.wait('done')
        dst.wait('done')
        src.wait('idle')
        dst.wait('idle')
    large = a/'large.bin'
    with large.open('wb') as f:
        f.truncate(128 * 1024 * 1024)
    sender.write(op='send', peer=receiver.id, paths=[str(large)], image=False)
    receiver.wait('progress')
    receiver.write(op='cancel')
    receiver.wait('error')
    receiver.wait('idle')
    sender.wait('error')
    sender.wait('idle')
    assert [p.name for p in b.iterdir()] == ['identity']
    sender.close()
    # Restart with a queued removal, as when the other computer was offline.
    sender = Device(a, pending={receiver.id: request['token']})
    sender.discover(receiver)
    removal = receiver.wait('revoke')
    assert removal['id'] == sender.id and removal['token'] == request['token']
    receiver.write(op='ack', ok=True)
    assert receiver.wait('unpaired')['id'] == sender.id
    assert sender.wait('delivered')['id'] == receiver.id
    receiver.wait('idle')
    for src, dst in [(sender, receiver), (receiver, sender)]:
        src.write(op='send', peer=dst.id, paths=[], text='blocked', image=False)
        assert src.wait('error')['message'] == 'Unpaired device'
    sender.close()
    receiver.close()
    # A delayed removal from an older pairing must not revoke the new one.
    receiver = Device(b, sender.id, sessions={sender.id: 'f' * 64})
    sender = Device(a, pending={receiver.id: request['token']})
    sender.discover(receiver)
    sender.wait('delivered')
    receiver.wait('idle')
    receiver.discover(sender)
    receiver.write(op='send', peer=sender.id, paths=[], text='test', image=False)
    assert receiver.wait('error')['message'] == 'peer_unpaired'
    sender.wait('error')
    sender.close()
    receiver.close()
    # Pre-upgrade pairings have no generation. A failed disk write must not
    # acknowledge the removal; rediscovery retries without user intervention.
    receiver = Device(b, sender.id)
    sender = Device(a, pending={receiver.id: ''})
    sender.discover(receiver)
    assert receiver.wait('revoke')['token'] == ''
    receiver.write(op='ack', ok=False)
    assert receiver.wait('error')['message'] == 'pair_save_failed'
    receiver.wait('idle')
    threading.Event().wait(1.1)  # Discovery suppresses duplicate broadcasts for one second.
    sender.discover(receiver)
    assert receiver.wait('revoke')['id'] == sender.id
    receiver.write(op='ack', ok=True)
    receiver.wait('unpaired')
    assert sender.wait('delivered')['token'] == ''
    sender.close()
    receiver.close()
    blocked = b/'not-a-directory'
    blocked.write_bytes(b'keep')
    receiver = Device(b, sender.id, blocked)
    sender = Device(a, receiver.id)
    sender.discover(receiver)
    sender.write(op='send', peer=receiver.id, paths=[str(png)], image=False)
    reason = sender.wait('error')['message']
    assert reason == 'peer_save_failed', reason
    assert blocked.read_bytes() == b'keep'
    print('Pairing, import and save errors, encrypted clipboard, image and cancellation passed.')

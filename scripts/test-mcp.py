"""Exercise the packaged stdio executable without touching the user's clipboard."""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile

with tempfile.TemporaryDirectory() as tmp, socket.socket() as listener:
    exe = shutil.copy2(sys.argv[1], tmp)
    listener.bind(('127.0.0.1', 0))
    listener.listen()
    listener.settimeout(8)
    session = Path(tmp, 'session.json')
    nonce = 'a' * 64
    session.write_text(json.dumps({'port': listener.getsockname()[1], 'nonce': nonce}))
    client = subprocess.Popen([exe], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding='utf8',
                              env=dict(os.environ, TRAYCLIP_MCP_TOKEN='fixture'))
    def respond(name, args, data):
        conn, _ = listener.accept()
        with conn:
            conn.settimeout(5)
            conn.sendall(nonce.encode())
            req = json.load(conn.makefile('rb'))
            assert req == dict(protocol=1, token='fixture', name=name, arguments=args)
            conn.sendall(json.dumps({'data': data}).encode())
    def send(method, params, request_id=None):
        message = dict(jsonrpc='2.0', method=method, params=params)
        if request_id is not None:
            message['id'] = request_id
        print(json.dumps(message), file=client.stdin, flush=True)

    def receive(expected):
        message = json.loads(client.stdout.readline())
        assert message['jsonrpc'] == '2.0' and message['id'] == expected, message
        return message

    try:
        send('tools/list', {}, 0)
        assert 'error' in receive(0)
        send('initialize', {'protocolVersion': '2025-11-25', 'capabilities': {}, 'clientInfo': {'name': 'test', 'version': '1'}}, 1)
        respond('authenticate', {}, True)
        assert receive(1)['result']['protocolVersion'] == '2025-11-25'
        send('notifications/initialized', {})
        send('tools/list', {}, 2)
        respond('authenticate', {}, True)
        tools = receive(2)['result']['tools']
        cases = {
            'list_groups': {}, 'list_clips': {'limit': 1, 'pinned': True},
            'search_clips': {'query': '中文'}, 'get_clip': {'id': 5},
            'get_clips': {'ids': [5, 1]}, 'get_clipboard': {},
            'set_clipboard': {'text': '中文' * 16000}, 'create_clip': {'group_id': 1, 'text': 'test'},
            'move_clip': {'id': 5, 'group_id': 2}, 'pin_clip': {'id': 1, 'pinned': False}
        }
        assert len(tools) == 10 and {t['name'] for t in tools} == set(cases)
        writes = {'set_clipboard', 'create_clip', 'move_clip', 'pin_clip'}
        for t in tools:
            assert t['annotations']['readOnlyHint'] == (t['name'] not in writes)
        send('tools/call', {'name':'delete_clip'}, 3)
        assert 'error' in receive(3)
        for name, args in cases.items():
            send('tools/call', {'name':name, 'arguments':args}, name)
            respond(name, args, ['a\nb', '中文'])
            result = receive(name)['result']
            assert not result['isError'] and json.loads(result['content'][0]['text']) == ['a\nb', '中文']
        session.unlink()
        send('tools/call', {'name':'list_groups'}, 4)
        assert receive(4)['result']['isError']
        client.stdin.close()
        assert client.wait(timeout=5) == 0
    finally:
        if client.poll() is None:
            client.kill()
            client.wait()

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
    def respond(name, args, data, error=None):
        conn, _ = listener.accept()
        with conn:
            conn.settimeout(5)
            conn.sendall(nonce.encode())
            req = json.load(conn.makefile('rb'))
            assert req == dict(protocol=2, token='fixture', name=name, arguments=args)
            conn.sendall(json.dumps({'error': error} if error else {'data': data}).encode())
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
        cases = {
            'get_stats': {}, 'get_clip_image': {'id': 4}, 'get_clipboard_image': {}, 'ocr_image': {'id': 4},
            'create_group': {'name': 'new'}, 'rename_group': {'name':'abc','group_id': 2},
            'update_clip': {'id':1,'text':'edit'}, 'delete_clip': {'id':3}, 'delete_group': {'group_id':2},
            'list_groups': {}, 'list_clips': {'limit': 1, 'pinned': True},
            'search_clips': {'query': '中文'}, 'get_clip': {'id': 5},
            'get_clips': {'ids': [5, 1]}, 'get_clipboard': {},
            'set_clipboard': {'text': '中文' * 16000}, 'create_clip': {'group_id': 1, 'text': 'test'},
            'move_clip': {'id': 5, 'group_id': 2}, 'pin_clip': {'id': 1, 'pinned': False}
        }
        send('tools/list', {}, 9)
        respond('capabilities', {}, ['get_stats'])
        assert [t['name'] for t in receive(9)['result']['tools']] == ['get_stats']
        send('tools/list', {}, 2)
        respond('capabilities', {}, list(cases))
        tools = receive(2)['result']['tools']
        assert len(tools) == 19 and {t['name'] for t in tools} == set(cases)
        writes = {'create_group', 'rename_group', 'update_clip', 'delete_clip', 'delete_group', 'set_clipboard', 'create_clip', 'move_clip', 'pin_clip'}
        for t in tools:
            assert t['annotations']['readOnlyHint'] == (t['name'] not in writes)
        send('tools/call', {'name':'clear_history'}, 3)
        assert 'error' in receive(3)
        for name, args in cases.items():
            send('tools/call', {'name':name, 'arguments':args}, name)
            respond(name, args, ['a\nb', '中文'])
            result = receive(name)['result']
            assert not result['isError'] and json.loads(result['content'][0]['text']) == ['a\nb', '中文']
        send('tools/call', {'name': 'get_clip_image', 'arguments': {'id': 7}}, 5)
        image = {'type': 'image', 'mimeType': 'image/png', 'data': 'aGVsbG8='}
        respond('get_clip_image', {'id': 7}, image)
        assert receive(5)['result']['content'] == [image]
        send('tools/call', {'name': 'delete_clip', 'arguments': {'id': 7}}, 6)
        respond('delete_clip', {'id': 7}, None, 'permission_denied')
        denied = receive(6)['result']
        assert denied['isError'] and denied['structuredContent']['error']['code'] == 'permission_denied'
        session.unlink()
        send('tools/call', {'name':'list_groups'}, 4)
        assert receive(4)['result']['isError']
        client.stdin.close()
        assert client.wait(timeout=5) == 0
    finally:
        if client.poll() is None:
            client.kill()
            client.wait()

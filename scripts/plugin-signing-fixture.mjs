import { generateKeyPairSync, createHash, createPublicKey } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';
const dir = process.argv[2];
const key = join(dir, 'fixture.pem');
writeFileSync(key, generateKeyPairSync('ed25519').privateKey.export({ format: 'pem', type: 'pkcs8' }), { mode: 0o600 });
const assets = {};
for (const target of Object.keys(JSON.parse(readFileSync('config/transfer-engine.json')).assets)) {
    const bytes = Buffer.from(target);
    writeFileSync(join(dir, `trayclip-transfer-${target}.bin`), bytes);
    assets[target] = { size: bytes.length, sha256: createHash('sha256').update(bytes).digest('hex') };
}
writeFileSync(join(dir, 'transfer-engine.json'), JSON.stringify({ version: '1.2.3', release_tag: 'transfer-v1.2.3', assets }));
process.argv.splice(2, 1, key, 'transfer', '0.1.0', dir, dir);
await import('./sign-plugin.mjs');

// Exercise the Actions entry point on the same indexes with a disposable key.
process.env.TRAYCLIP_PLUGIN_PRIVATE_KEY = readFileSync(key, 'utf8');
process.env.TRAYCLIP_PLUGIN_PUBLIC_KEY = '0'.repeat(64);
process.env.ENGINE_TAG = 'transfer-v1.2.4';
process.argv[2] = '--env';
await assert.rejects(import('./sign-plugin.mjs?wrong-key'), /does not match/);
const pub = createPublicKey(process.env.TRAYCLIP_PLUGIN_PRIVATE_KEY);
process.env.TRAYCLIP_PLUGIN_PUBLIC_KEY = Buffer.from(pub.export({ format: 'jwk' }).x, 'base64url').toString('hex');
await assert.rejects(import('./sign-plugin.mjs?wrong-tag'), /tag mismatch/);
process.env.ENGINE_TAG = 'transfer-v1.2.3';
await import('./sign-plugin.mjs?actions');
const repo = JSON.parse(readFileSync('config/distribution.json')).github_repository;
const archive = target => join(dir, `trayclip-ocr-1.0.0-${target}.zip`);
for (const [target, asset] of Object.entries(assets)) {
    writeFileSync(archive(target), target);
    writeFileSync(join(dir, `ocr-engine-${target}.json`), JSON.stringify({
        version: '1.0.0', target, archive_size: asset.size, archive_sha256: asset.sha256,
        url: `https://github.com/${repo}/releases/download/ocr-v1.0.0/trayclip-ocr-1.0.0-${target}.zip`,
    }));
}
process.env.ENGINE_TAG = 'ocr-v1.0.0';
process.argv[3] = 'ocr';
const last = Object.keys(assets).at(-1);
writeFileSync(archive(last), 'corrupt');
await assert.rejects(import('./sign-plugin.mjs?corrupt'), /does not match manifest/);
writeFileSync(archive(last), last);
await import('./sign-plugin.mjs?ocr');
process.argv[3] = 'renew';
await import('./sign-plugin.mjs?renew');
for (const target of Object.keys(assets)) {
    const signed = JSON.parse(readFileSync(join(dir, `${target}.json`)));
    const index = JSON.parse(signed.payload);
    assert.equal(index.revision, 4);
    assert.deepEqual(index.releases.map(item => item.plugin), ['transfer', 'ocr']);
}
// Older hosts reject unknown plugin names, so MCP must never enter their shared index.
for (const target of Object.keys(assets)) writeFileSync(join(dir, `trayclip-mcp-${target}.bin`), target);
writeFileSync(join(dir, 'mcp-engine.json'), JSON.stringify({version: '0.2.0', release_tag: 'mcp-v0.2.0', assets}));
process.env.ENGINE_TAG = 'mcp-v0.2.0';
process.argv[3] = 'mcp';
process.argv[4] = '0.6.0';
await import('./sign-plugin.mjs?mcp');
process.argv[3] = 'renew-mcp';
await import('./sign-plugin.mjs?renew-mcp');
for (const target of Object.keys(assets)) {
    const readIndex = name => JSON.parse(JSON.parse(readFileSync(join(dir, name))).payload);
    assert.equal(readIndex(`mcp-${target}.json`).revision, 2);
    assert.equal(readIndex(`${target}.json`).revision, 4);
}

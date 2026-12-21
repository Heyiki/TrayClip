// Sign only reviewed release metadata. The signing key stays outside the checkout.
import { createHash, createPrivateKey, createPublicKey, sign, verify } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';

const [keyFile, plugin, minimum, source, output = 'config/plugins'] = process.argv.slice(2);
const read = file => JSON.parse(readFileSync(file, 'utf8'));
const stable = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/;
const renew = plugin === 'renew' || plugin === 'renew-mcp';
const prefix = plugin === 'mcp' || plugin === 'renew-mcp' ? 'mcp-' : '';
if (!renew && (!['ocr', 'transfer', 'mcp'].includes(plugin) || !stable.test(minimum) || !source))
    throw Error('Usage: node scripts/sign-plugin.mjs PRIVATE.pem ocr|transfer|mcp MIN_APP ASSET_DIR [OUTPUT_DIR]');
const automated = keyFile === '--env';
const key = createPrivateKey(automated ? process.env.TRAYCLIP_PLUGIN_PRIVATE_KEY : readFileSync(keyFile));
if (key.asymmetricKeyType !== 'ed25519') throw Error('Expected Ed25519');
const pub = createPublicKey(key);
const publicHex = Buffer.from(pub.export({ format: 'jwk' }).x, 'base64url').toString('hex');
if (automated && publicHex !== process.env.TRAYCLIP_PLUGIN_PUBLIC_KEY?.toLowerCase())
    throw Error('Signing key does not match TRAYCLIP_PLUGIN_PUBLIC_KEY');
const repository = read('config/distribution.json').github_repository;
const targets = Object.keys(read('config/transfer-engine.json').assets);
const now = Math.floor(Date.now() / 1000);
const existing = targets.filter(target => existsSync(join(output, `${prefix}${target}.json`)));
if ((renew || existing.length) && existing.length !== targets.length) throw Error('Incomplete previous index');
let expectedTag = automated ? process.env.ENGINE_TAG : undefined;
function appendRelease(target, releases) {
    const meta = read(join(source, plugin === 'ocr' ? `ocr-engine-${target}.json` : `${plugin}-engine.json`));
    const { version } = meta;
    expectedTag ??= `${plugin}-v${version}`;
    if (expectedTag !== `${plugin}-v${version}`) throw Error('Release tag mismatch');
    const asset = plugin === 'ocr' ? meta : meta.assets[target];
    if (!stable.test(version) || !asset || (plugin === 'ocr'
        ? meta.target !== target || meta.url !== `https://github.com/${repository}/releases/download/ocr-v${version}/trayclip-ocr-${version}-${target}.zip`
        : meta.release_tag !== `${plugin}-v${version}` || !/^[0-9a-f]{64}$/.test(asset.sha256) || !(asset.size > 0)))
        throw Error(`Invalid release for ${target}`);
    const ocr = plugin === 'ocr';
    const bytes = readFileSync(join(source, ocr ? `trayclip-ocr-${version}-${target}.zip` : `trayclip-${plugin}-${target}.bin`));
    if (bytes.length !== (ocr ? asset.archive_size : asset.size) || bytes.length > (ocr ? 128 : 16) * 1024 * 1024 ||
        createHash('sha256').update(bytes).digest('hex') !== (ocr ? asset.archive_sha256 : asset.sha256))
        throw Error(`Release asset does not match manifest for ${target}`);
    const protocol = plugin === 'mcp' && !version.startsWith('0.1.') ? 2 : 1;
    if (protocol === 2 && /^0\.[0-5]\./.test(minimum)) throw Error('MCP protocol 2 requires TrayClip 0.6.0 or later');
    const item = { plugin, version, min_app: minimum, protocol, asset };
    const prior = releases.find(r => r.plugin === plugin && r.version === version);
    if (prior && JSON.stringify(prior) !== JSON.stringify(item)) throw Error('Cannot replace an existing release');
    if (!prior) releases.push(item);
}
const files = targets.map(target => {
    const path = join(output, `${prefix}${target}.json`);
    let revision = 0, releases = [];
    if (existsSync(path)) {
        const { payload, signature } = read(path);
        if (!verify(null, Buffer.from(payload), pub, Buffer.from(signature, 'hex'))) throw Error('Invalid previous signature');
        const old = JSON.parse(payload);
        if (old.repository !== repository || old.target !== target) throw Error('Distribution mismatch');
        ({ revision, releases } = old);
    }
    if (!renew) appendRelease(target, releases);
    const payload = JSON.stringify({ repository, target, revision: revision + 1, expires: now + 90 * 86400, releases });
    const signed = JSON.stringify({ payload, signature: sign(null, Buffer.from(payload), key).toString('hex') });
    if (Buffer.byteLength(signed) + 1 > 1024 * 1024) throw Error('Plugin index too large');
    return [path, signed];
});
mkdirSync(output, { recursive: true });
for (const [path, signed] of files) writeFileSync(path, signed + '\n');
if (!automated) console.log('TRAYCLIP_PLUGIN_PUBLIC_KEY=' + publicHex);

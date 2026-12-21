# Distribution Repository

`distribution.json` is the single build-time configuration for the desktop
application's GitHub distribution repository:

```json
{
   "github_repository": "Heyiki/TrayClip"
}
```

Use an `owner/repository` value, not a URL. This controls application update
checks, OCR engine asset URLs, OCR manifest repository validation, and the
release workflow's repository guard. The GitHub host and endpoint structure
remain fixed.

After changing it, regenerate the OCR package/manifest and rebuild the
application. Cargo tracks changes to this file automatically. An old manifest
for a different repository will be rejected, not silently redirected.

This file is not a runtime setting. Editing or adding it next to an installed
application does not change that application's download source. There is no
fallback to Git remotes or environment-based repository discovery.

The About page and official website retain their original `Heyiki/TrayClip`
links and do not read this configuration. Changing the distribution repository
does not change project attribution.

Before publishing, confirm that the configured repository's release contains
the exact OCR ZIP referenced by each application's embedded manifest.

## Independent official plugin updates

`ocr-engine.json` and `transfer-engine.json` pin the baseline for fresh installs
and offline imports. App builds verify those assets independently of the helper
source versions. Existing installations need no migration. Only the main window
can check for updates or apply a specific version of an installed plugin. The
check is manual; there is no background updater or automatic installation.

### First deployment

1. Keep one Ed25519 private key **outside the checkout** on the signing machine.
   Back it up securely. The signer accepts an unencrypted PKCS#8 PEM file with
   access restricted to the release operator. Never commit or upload it.
2. On a personal device, generate the key once, then print **only** the raw
   public key as hexadecimal. Use an empty private directory outside the repo;
   never overwrite an existing key. Keep a separate encrypted backup and verify
   that the restored file produces the same public value.

```sh
openssl genpkey -algorithm ED25519 -out signing.pem
node -e "const c=require('node:crypto');const k=c.createPublicKey(require('node:fs').readFileSync('signing.pem'));console.log(Buffer.from(k.export({format:'jwk'}).x,'base64url').toString('hex'))"
```

3. In the distribution repository set Actions **variable**
   `TRAYCLIP_PLUGIN_PUBLIC_KEY` to the 64 hex characters before building the app.
   Create the `plugin-release` **Environment** and put the full multiline PEM
   (including delimiters) in its **environment secret**
   `TRAYCLIP_PLUGIN_PRIVATE_KEY`. Do not use a repository-wide secret. Restrict
   deployments to the default branch and protected `ocr-v*` / `transfer-v*` / `mcp-v*` tags.
   Restrict who can create those tags and edit workflows; use required reviewers
   if available. Approvals also apply to renewal runs. A restore needs the
   original key; GitHub Secrets is not the backup.
4. Merge the workflow and signer to the default branch before creating plugin
   tags. Publish a compatible plugin as below to seed the indexes and release
   the app once with the public key. Without it the build only trusts embedded
   baselines. Changing keys requires a new app build and index migration.

### Publishing a compatible update

Use the existing engine workflow with an increased helper version. Review the
four platforms and publish the draft manually as a **pre-release**. Do not use
`GITHUB_TOKEN` to publish the draft; it would not trigger the downstream
release workflow. Transfer updates require `--self-test`; the original 0.1.0
binary is a baseline only. OCR updates must use the existing models. Both
helpers use protocol 1 except MCP 0.2.x, which uses protocol 2.

`Sign plugin indexes` runs on published `ocr-v*` / `transfer-v*` / `mcp-v*` pre-releases.
It uses the default branch's `package.json` version as the minimum compatible
host. The signing job reads only published assets and verifies the tag, hashes,
prior signatures and key pair. It does not run downloaded binaries. Only the
Node signing step receives the private key, in memory. A separate write job
pushes only `config/plugins/*.json` to the default branch without force. If
branch protection blocks that push, download the `signed-indexes` artifact and
submit those four files together via PR against the same base. If the base has
changed, re-run against the current branch rather than overwriting newer indexes.

For recovery run **Sign plugin indexes** manually from the default branch with
the original tag and minimum version. Existing version metadata is immutable.
Leave the tag empty to renew the current indexes. A monthly scheduled run also
renews them before the 90-day expiry. Check for failed or pending approval runs.
The first release creates the indexes; renewal never creates an empty index.

### MCP release

Merge the workflows into the default branch before running **Release MCP Server**.
Review the `mcp-v0.2.1` draft (`mcp-engine.json` and four `trayclip-mcp-*.bin`
assets), publish as a pre-release, and verify the signing workflow commits
`config/plugins/mcp-<target>.json` for all four targets before releasing the app.
The separate index keeps 0.5.1 clients from parsing an unknown plugin type.
Only the signed index is used for MCP installation and updates (minimum host
0.6.0 for MCP 0.2.x; retain protocol 1 entries for older hosts). Never replace
assets for a version already in the signed index; publish a new patch version
when rebuilding changed code. The helper uses the per-user local app data `mcp` directory and a
loopback-only session. The stdio client config contains a private MCP access token, never a signing key.

### Local fallback on a trusted personal device

Download the reviewed original release assets into a clean directory. Transfer
needs `transfer-engine.json` and all four `.bin` files; OCR needs the four
`ocr-engine-<target>.json` files and matching ZIPs. From the current default
branch run only the command for the changed plugin (replace paths and minimum):

```sh
node scripts/sign-plugin.mjs /private/signing.pem transfer 0.5.0 /reviewed/transfer
node scripts/sign-plugin.mjs /private/signing.pem ocr 0.5.0 /reviewed/ocr
node scripts/sign-plugin.mjs /private/signing.pem mcp 0.6.0 /reviewed/mcp
node scripts/sign-plugin.mjs /private/signing.pem renew-mcp
node scripts/sign-plugin.mjs /private/signing.pem renew
```

Review and commit all four indexes together. Never reset revision history.
The legacy OCR tag `v0.3.2` is a baseline, not an `ocr-v*` update.

Clients fetch the index for their target, verify the signature, repository,
platform, revision and expiration, and choose the highest compatible stable
version. Installation verifies the signed metadata again, stages and tests the
new executable, then atomically replaces the active selection. Failure before
that switch leaves the previous installation selected. The last installed
snapshot remains usable offline after expiry. Stop Transfer before updating;
OCR and Transfer keep their own job locks, model and pairing data. Updating
host UI, permissions, or incompatible protocols still requires an app release.

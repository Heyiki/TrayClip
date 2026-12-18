"""Build the optional engine and pin its exact bytes in the companion app."""
import hashlib
import os
from pathlib import Path
import shutil
import subprocess
import sys

root = Path(__file__).resolve().parents[1]
os.chdir(root)
ci = sys.argv[1:2] == ["--ci"]
target = sys.argv[2] if ci else next(
    line.split(": ")[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True
    ).splitlines() if line.startswith("host: ")
)
output = root / "src-tauri/target/transfer"
subprocess.run([
    "cargo", "build", "--locked", "--release", "--target", target,
    "--manifest-path", "src-tauri/transfer-engine/Cargo.toml", "--target-dir", output,
], check=True)
binary = output / target / "release" / ("trayclip-transfer.exe" if "windows" in target else "trayclip-transfer")
asset = output / f"trayclip-transfer-{target}.bin"
shutil.copyfile(binary, asset)
if "apple" in target:
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", asset], check=True)
digest = hashlib.sha256(asset.read_bytes()).hexdigest()
size = asset.stat().st_size
print(f"{asset}  SHA-256: {digest}", flush=True)
if ci:
    with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
        print(f"TRAYCLIP_TRANSFER_SHA256={digest}", file=env)
        print(f"TRAYCLIP_TRANSFER_BYTES={size}", file=env)
        print(f"TRAYCLIP_TRANSFER_TAG={os.environ['GITHUB_REF_NAME']}", file=env)
else:
    os.environ["TRAYCLIP_TRANSFER_SHA256"] = digest
    os.environ["TRAYCLIP_TRANSFER_BYTES"] = str(size)
    subprocess.run(["node", "node_modules/@tauri-apps/cli/tauri.js", *sys.argv[1:]], check=True)

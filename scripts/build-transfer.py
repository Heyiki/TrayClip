"""Build the optional engine and pin its exact bytes in the companion app."""
from transfer_release import metadata, version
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
info = metadata(asset)
digest, size = info["sha256"], info["size"]
print(f"{asset}  SHA-256: {digest}", flush=True)
if not ci:
    os.environ.pop("TRAYCLIP_TRANSFER_TAG", None)
    os.environ["TRAYCLIP_TRANSFER_VERSION"] = version()
    os.environ["TRAYCLIP_TRANSFER_SHA256"] = digest
    os.environ["TRAYCLIP_TRANSFER_BYTES"] = str(size)
    subprocess.run(["node", "node_modules/@tauri-apps/cli/tauri.js", *sys.argv[1:]], check=True)

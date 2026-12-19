"""Pin the signed transfer binaries, not a particular application build."""
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import tomllib

from distribution import load_repository

ROOT = Path(__file__).resolve().parents[1]
PIN = ROOT / "config/transfer-engine.json"
TARGETS = ("aarch64-apple-darwin", "x86_64-apple-darwin",
           "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu")


def version():
    cargo = ROOT / "src-tauri/transfer-engine/Cargo.toml"
    value = tomllib.loads(cargo.read_text(encoding="utf-8"))["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+", value):
        raise ValueError("Expected a numeric transfer engine version")
    return value


def metadata(path):
    size = path.stat().st_size
    if not 0 < size <= 16 * 1024 * 1024:
        raise ValueError("Invalid transfer engine size")
    return {"size": size, "sha256": hashlib.sha256(path.read_bytes()).hexdigest()}


def validate(pin, expected):
    if pin["version"] != expected or pin["release_tag"] != f"transfer-v{expected}":
        raise ValueError(f"Publish transfer-v{expected} and update config/transfer-engine.json first")
    if set(pin["assets"]) != set(TARGETS):
        raise ValueError("Publish Release Transfer Engine and copy its four-platform manifest to config/transfer-engine.json")
    for item in pin["assets"].values():
        if type(item["size"]) is not int or not 0 < item["size"] <= 16 * 1024 * 1024 or not re.fullmatch("[a-f0-9]{64}", item["sha256"]):
            raise ValueError("Invalid transfer asset pin")


def download(tag, target, directory):
    name = f"trayclip-transfer-{target}.bin"
    subprocess.run(["gh", "release", "download", tag, "--repo", load_repository(),
                    "--pattern", name, "--dir", directory], check=True)
    return directory / name


def verify(path, pin, target):
    if metadata(path) != pin["assets"][target]:
        raise ValueError(f"Transfer binary changed for {target}; refusing to repin")


def main():
    command = sys.argv[1]
    pin = json.loads(PIN.read_text(encoding="utf-8"))
    current = pin["version"] if command in ("check", "reuse") else version()
    if not re.fullmatch(r"\d+\.\d+\.\d+", current):
        raise ValueError("Invalid transfer baseline")
    tag = f"transfer-v{current}"
    if command == "prepare":
        initial = current == "0.1.0" and pin == {"version": current, "release_tag": tag, "assets": {}}
        if not initial and tuple(map(int, current.split("."))) <= tuple(map(int, pin["version"].split("."))):
            raise ValueError("Increase the transfer engine version before publishing")
        print(tag)
        return
    if command == "check":
        validate(pin, current)
        return
    if command == "manifest":
        assets = {target: metadata(Path(f"trayclip-transfer-{target}.bin")) for target in TARGETS}
        result = {"version": current, "release_tag": tag, "assets": assets}
        validate(result, current)
        Path("transfer-engine.json").write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")
        return
    with tempfile.TemporaryDirectory() as tmp:
        if command != "reuse" or sys.argv[2] not in TARGETS:
            raise ValueError("Expected reuse <platform>")
        target = sys.argv[2]
        validate(pin, current)
        draft = subprocess.check_output(["gh", "release", "view", tag, "--repo", load_repository(),
                                         "--json", "isDraft", "--jq", ".isDraft"], text=True)
        if draft.strip() != "false":
            raise ValueError(f"Publish {tag} before using it in an application release")
        verify(download(tag, target, Path(tmp)), pin, target)
        asset = pin["assets"][target]
        with open(os.environ["GITHUB_ENV"], "a", encoding="utf-8") as env:
            print(f"TRAYCLIP_TRANSFER_VERSION={current}", file=env)
            print(f"TRAYCLIP_TRANSFER_TAG={tag}", file=env)
            print(f"TRAYCLIP_TRANSFER_SHA256={asset['sha256']}", file=env)
            print(f"TRAYCLIP_TRANSFER_BYTES={asset['size']}", file=env)


if __name__ == "__main__":
    main()

"""Check the Cargo and desktop npm lockfiles against OSV (Python 3.11+)."""

import json
from pathlib import Path
import subprocess
import sys
import tomllib


ROOT = Path(__file__).resolve().parents[1]

# December 2026 review of the Windows and Android target graphs. Keep these
# exceptions tied to exact versions and advisory IDs; reassess on graph changes.
REVIEWED = {
    ("crates.io", "chrono", "0.4.45", "RUSTSEC-2026-0543"): "unmaintained dependency",
    ("crates.io", "crypto-hash", "0.3.4", "RUSTSEC-2025-0060"): "unmaintained dependency",
    ("crates.io", "glib", "0.18.5", "GHSA-wrw7-89jp-8q8g"): "outside Windows/Android target graphs",
    ("crates.io", "glib", "0.18.5", "RUSTSEC-2024-0429"): "outside Windows/Android target graphs",
    ("crates.io", "proc-macro-error", "1.0.4", "RUSTSEC-2024-0370"): "outside Windows/Android target graphs",
    # librqbit-utp 0.7.0 uses SharedRb<Heap<u8>>; u8 has no panicking Drop.
    ("crates.io", "ringbuf", "0.4.8", "RUSTSEC-2026-0293"): "reviewed byte-buffer use; track upstream fix",
    # The Tauri notification and opener plugins require zbus 5. The fix starts in 6.9.0.
    ("crates.io", "zbus", "5.19.0", "RUSTSEC-2026-0724"): "Linux/BSD D-Bus dependency outside Windows/Android target graphs",
    ("crates.io", "zbus_names", "4.3.5", "RUSTSEC-2026-0371"): "outside Windows/Android target graphs",
    ("crates.io", "zvariant", "5.15.1", "RUSTSEC-2026-0370"): "outside Windows/Android target graphs",
    ("crates.io", "zvariant_derive", "5.15.1", "RUSTSEC-2026-0372"): "outside Windows/Android target graphs",
}


def locked_packages():
    cargo = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    npm = json.loads((ROOT / "apps/desktop/package-lock.json").read_text(encoding="utf-8"))
    packages = {
        ("crates.io", package["name"], package["version"])
        for package in cargo["package"]
        if package.get("source", "").startswith("registry+")
    }
    for path, package in npm["packages"].items():
        if "node_modules/" in path and package.get("version") and package.get("resolved", "").startswith("https://registry.npmjs.org/"):
            packages.add(("npm", package.get("name") or path.rsplit("node_modules/", 1)[-1], package["version"]))
    return sorted(packages)


def query(requests):
    result = subprocess.run(
        ["curl.exe" if sys.platform == "win32" else "curl", "--silent", "--show-error", "--fail-with-body",
         "--max-time", "40", "--retry", "2", "--header", "Content-Type: application/json",
         "--data-binary", "@-", "https://api.osv.dev/v1/querybatch"],
        input=json.dumps({"queries": requests}).encode("utf-8"), capture_output=True, check=True,
    )
    responses = json.loads(result.stdout)["results"]
    if len(responses) != len(requests):
        raise ValueError("OSV response count does not match the submitted queries")
    return responses


def main():
    packages = locked_packages()
    unreviewed = 0
    print(f"Checking {len(packages)} locked registry package versions", flush=True)
    for start in range(0, len(packages), 100):
        batch = packages[start:start + 100]
        requests = [{"package": {"ecosystem": ecosystem, "name": name}, "version": version}
                    for ecosystem, name, version in batch]
        for package, request, result in zip(batch, requests, query(requests)):
            advisories = result.get("vulns", [])
            while token := result.get("next_page_token"):
                result = query([{**request, "page_token": token}])[0]
                advisories.extend(result.get("vulns", []))
            for advisory in advisories:
                key = (*package, advisory["id"])
                reason = REVIEWED.get(key)
                if reason:
                    print("REVIEWED", *key, reason)
                else:
                    print("REVIEW NEEDED", *key)
                    unreviewed += 1
    print(f"{unreviewed} unreviewed advisory matches")
    return int(unreviewed != 0)


if __name__ == "__main__":
    sys.exit(main())

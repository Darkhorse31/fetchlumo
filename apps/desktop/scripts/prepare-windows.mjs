import { spawnSync } from "node:child_process";
import { fileURLToPath } from "node:url";

if (process.platform === "win32") {
  const script = fileURLToPath(new URL("../../../scripts/prepare-windows-sidecars.ps1", import.meta.url));
  // A pwsh parent can export module paths which exclude Windows PowerShell's
  // built-in modules. Let the child reconstruct its native module search path.
  const env = { ...process.env };
  for (const key of Object.keys(env)) {
    if (key.toLowerCase() === "psmodulepath") delete env[key];
  }
  const result = spawnSync("powershell.exe", ["-NoProfile", "-NonInteractive", "-File", script], { env, windowsHide: true, stdio: "inherit" });
  if (result.error) throw result.error;
  process.exitCode = result.status ?? 1;
}

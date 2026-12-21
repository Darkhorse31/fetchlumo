import {
  sendNative,
  pingFailureFromResponse,
  refreshSettingsFromApp,
  getCachedSettings,
} from "./native.js";

const api = globalThis.browser ?? globalThis.chrome;
const statusEl = document.getElementById("status-text");
const statusDetailEl = document.getElementById("status-detail");
const toggle = document.getElementById("toggle-enabled");
const toggleSilent = document.getElementById("toggle-silent");
const toggleVideoGrab = document.getElementById("toggle-video-grab");
const refreshBtn = document.getElementById("btn-refresh");
const captureRecovery = document.getElementById("capture-recovery");
const extIdEl = document.getElementById("ext-id");

if (extIdEl) {
  try {
    extIdEl.textContent = api.runtime.id;
  } catch {
    extIdEl.textContent = "";
  }
}

async function pingWithRetry() {
  const deadline = Date.now() + 4500;
  let last = null;
  while (Date.now() < deadline) {
    last = await sendNative({ type: "ping" });
    if (last?.ok && last.connected) return last;
    await new Promise((r) => setTimeout(r, 600));
  }
  return last;
}

async function refreshStatus() {
  statusEl.textContent = "Checking connection…";
  statusEl.className = "muted";
  if (statusDetailEl) {
    statusDetailEl.textContent = "";
    statusDetailEl.className = "muted";
  }
  const res = await pingWithRetry();
  const ok = Boolean(res?.ok && res.connected);
  if (ok) {
    statusEl.textContent = "Connected to Fetchlumo";
    statusEl.className = "muted connected";
    if (statusDetailEl) statusDetailEl.textContent = "";
  } else {
    const reason = pingFailureFromResponse(res);
    statusEl.textContent = reason?.short ?? "Fetchlumo not reachable";
    statusEl.className = "muted disconnected";
    if (statusDetailEl) {
      statusDetailEl.textContent = reason?.detail || "Fetchlumo did not answer. Click Refresh connection to retry.";
      statusDetailEl.className = "muted disconnected";
    }
  }
  await refreshSettingsFromApp();
  const s = getCachedSettings();
  toggle.checked = s.enabled !== false;
  if (toggleSilent) toggleSilent.checked = Boolean(s.silentAdd);
  if (toggleVideoGrab) {
    const local = await api.storage.local.get("jyroxaVideoGrab");
    const fromApp = s.videoGrabEnabled !== false;
    toggleVideoGrab.checked = local.jyroxaVideoGrab !== false && fromApp;
  }
}

toggle.addEventListener("change", async () => {
  const enabled = toggle.checked;
  await api.storage.local.set({ jyroxaEnabled: enabled });
  const local = await api.storage.local.get("jyroxaSettings");
  const merged = { ...(local.jyroxaSettings || {}), enabled };
  await api.storage.local.set({ jyroxaSettings: merged });
});

toggleVideoGrab?.addEventListener("change", async () => {
  const on = toggleVideoGrab.checked;
  await api.storage.local.set({ jyroxaVideoGrab: on });
  const tabs = await api.tabs.query({});
  for (const t of tabs) {
    if (t.id != null) {
      try {
        await api.tabs.sendMessage(t.id, { type: "video-grab-refresh" });
      } catch {
      }
    }
  }
});

toggleSilent?.addEventListener("change", async () => {
  const silent_add = toggleSilent.checked;
  const res = await sendNative({ type: "set_silent_add", silent_add });
  if (!res?.ok) {
    toggleSilent.checked = !silent_add;
    if (statusDetailEl) {
      statusDetailEl.textContent = res?.error || "Could not update Fetchlumo setting.";
      statusDetailEl.className = "muted disconnected";
    }
    return;
  }
  const local = await api.storage.local.get("jyroxaSettings");
  const merged = { ...(local.jyroxaSettings || {}), silent_add };
  await api.storage.local.set({ jyroxaSettings: merged });
});

async function refreshCapture(retry = false) {
  try {
    const response = await api.runtime.sendMessage({ type: "capture-recovery", retry });
    if (!Array.isArray(response?.pending)) throw new Error("Missing recovery status");
    const { pending } = response;
    const messages = [];
    if (pending.includes("cancelled")) {
      messages.push("A handoff is waiting for Fetchlumo. Start Fetchlumo and refresh the connection. Starting the download again could create a duplicate.");
    }
    if (pending.includes("cancelling")) {
      messages.push("Browser cancellation could not be confirmed. Check the browser downloads and the Fetchlumo queue before restarting the download.");
    }
    captureRecovery.textContent = messages.join(" ");
    captureRecovery.hidden = messages.length === 0;
  } catch {
    captureRecovery.textContent = "Handoff recovery status is unavailable. Refresh the connection to check again.";
    captureRecovery.hidden = false;
  }
}

refreshBtn.addEventListener("click", () => {
  void refreshStatus();
  void refreshCapture(true);
});

void refreshStatus();
void refreshCapture();

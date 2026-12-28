import {
  sendNative,
  pingFailureFromResponse,
  refreshSettingsFromApp,
  getCachedSettings,
} from "./native.js";
import {
  CAPTURE_POLICY_KEY,
  normalizeCapturePolicy,
  resolveCategoryOverrides,
} from "./capture-policy.js";
import { createConnectionHealth } from "./recapture.js";

const api = globalThis.browser ?? globalThis.chrome;
const statusEl = document.getElementById("status-text");
const statusDetailEl = document.getElementById("status-detail");
const toggle = document.getElementById("toggle-enabled");
const toggleSilent = document.getElementById("toggle-silent");
const toggleVideoGrab = document.getElementById("toggle-video-grab");
const refreshBtn = document.getElementById("btn-refresh");
const captureRecovery = document.getElementById("capture-recovery");
const extIdEl = document.getElementById("ext-id");
const healthPillEl = document.getElementById("health-pill");
const healthLabelEl = document.getElementById("health-label");
const recaptureUrlEl = document.getElementById("recapture-url");
const recaptureFilenameEl = document.getElementById("recapture-filename");
const recaptureBtn = document.getElementById("btn-recapture");
const recaptureMsgEl = document.getElementById("recapture-msg");
const connectionHealth = createConnectionHealth();
let activeTabInfo = { url: "", incognito: false };
const excludedDomainsEl = document.getElementById("policy-excluded-domains");
const includeExtEl = document.getElementById("policy-include-ext");
const excludeExtEl = document.getElementById("policy-exclude-ext");
const minSizeEl = document.getElementById("policy-min-size");
const categoryEls = Array.from(document.querySelectorAll(".policy-cat"));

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

function renderHealthPill() {
  if (!healthPillEl || !healthLabelEl) return;
  const st = connectionHealth.getStatus();
  healthPillEl.className = `health-pill ${st.state}`;
  const labels = {
    connected: "Connected",
    reconnecting: "Reconnecting",
    disconnected: "Disconnected",
    error: "Error",
  };
  const base = labels[st.state] || "Disconnected";
  healthLabelEl.textContent = st.lastConnectedText && st.state !== "connected"
    ? `${base} (${st.lastConnectedText})`
    : base;
  healthPillEl.title = st.detail || st.message;
}

async function refreshStatus() {
  connectionHealth.transition("ping_start");
  renderHealthPill();
  statusEl.textContent = "Checking connection…";
  statusEl.className = "muted";
  if (statusDetailEl) {
    statusDetailEl.textContent = "";
    statusDetailEl.className = "muted";
  }
  const res = await pingWithRetry();
  const ok = Boolean(res?.ok && res.connected);
  if (ok) {
    connectionHealth.transition("ping_success");
    renderHealthPill();
    statusEl.textContent = "Connected to Fetchlumo";
    statusEl.className = "muted connected";
    if (statusDetailEl) statusDetailEl.textContent = "";
  } else {
    connectionHealth.transition("ping_failure", res?.error);
    renderHealthPill();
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
  await loadPolicyUI(s);
}

let loadedFileTypesOverride = null;
let displayedCategories = {};

async function loadPolicyUI(appSettings) {
  const data = await api.storage.local.get(CAPTURE_POLICY_KEY);
  const policy = normalizeCapturePolicy(data?.[CAPTURE_POLICY_KEY]);
  loadedFileTypesOverride = policy.fileTypes;
  if (excludedDomainsEl) excludedDomainsEl.value = policy.excludedDomains.join(", ");
  if (includeExtEl) includeExtEl.value = policy.includeExtensions.join(", ");
  if (excludeExtEl) excludeExtEl.value = policy.excludeExtensions.join(", ");
  if (minSizeEl) minSizeEl.value = policy.minSizeMB > 0 ? String(policy.minSizeMB) : "";
  const effectiveCats = policy.fileTypes || appSettings?.fileTypes || {};
  displayedCategories = {};
  for (const cb of categoryEls) {
    const checked = effectiveCats[cb.value] !== false;
    cb.checked = checked;
    displayedCategories[cb.value] = checked;
  }
}

async function savePolicyFromUI() {
  const currentCategories = {};
  for (const cb of categoryEls) {
    currentCategories[cb.value] = cb.checked;
  }
  const fileTypes = resolveCategoryOverrides(
    loadedFileTypesOverride,
    displayedCategories,
    currentCategories
  );
  const policy = normalizeCapturePolicy({
    excludedDomains: excludedDomainsEl?.value || "",
    includeExtensions: includeExtEl?.value || "",
    excludeExtensions: excludeExtEl?.value || "",
    minSizeMB: minSizeEl?.value || 0,
    fileTypes,
  });
  loadedFileTypesOverride = policy.fileTypes;
  await api.storage.local.set({ [CAPTURE_POLICY_KEY]: policy });
}

for (const el of [excludedDomainsEl, includeExtEl, excludeExtEl, minSizeEl, ...categoryEls]) {
  el?.addEventListener("change", () => {
    void savePolicyFromUI();
  });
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

async function prefillActiveTabUrl() {
  if (!recaptureUrlEl || !api.tabs?.query) return;
  try {
    const tabs = await api.tabs.query({ active: true, currentWindow: true });
    const tab = tabs?.[0];
    if (tab) {
      activeTabInfo = { url: tab.url || "", incognito: Boolean(tab.incognito) };
      if (!tab.incognito && /^https?:\/\//i.test(tab.url || "")) {
        recaptureUrlEl.value = tab.url;
      }
    }
  } catch {
  }
}

if (recaptureBtn) {
  recaptureBtn.addEventListener("click", async () => {
    if (!recaptureMsgEl) return;
    recaptureMsgEl.textContent = "Sending…";
    recaptureMsgEl.className = "recapture-msg";
    recaptureBtn.disabled = true;
    try {
      const res = await api.runtime.sendMessage({
        type: "recapture-url",
        url: recaptureUrlEl?.value || "",
        filename: recaptureFilenameEl?.value || "",
        pageUrl: activeTabInfo.url,
        referrer: activeTabInfo.url,
        incognito: activeTabInfo.incognito,
      });
      if (res?.ok) {
        recaptureMsgEl.textContent = "Sent to Fetchlumo.";
        recaptureMsgEl.className = "recapture-msg ok";
      } else {
        recaptureMsgEl.textContent = res?.error || "Could not send URL to Fetchlumo.";
        recaptureMsgEl.className = "recapture-msg err";
      }
    } catch {
      recaptureMsgEl.textContent = "Could not communicate with Fetchlumo.";
      recaptureMsgEl.className = "recapture-msg err";
    } finally {
      recaptureBtn.disabled = false;
    }
  });
}

refreshBtn.addEventListener("click", () => {
  void refreshStatus();
  void refreshCapture(true);
});

void prefillActiveTabUrl();
void refreshStatus();
void refreshCapture();

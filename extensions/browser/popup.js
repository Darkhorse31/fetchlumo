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
  normalizeDomain,
  isDomainExcluded,
} from "./capture-policy.js";
import { SKIP_NEXT_KEY, captureStatusText } from "./capture-decision.js";
import { createConnectionHealth, validateManualUrl } from "./recapture.js";
import { buildResourceList, summarizeResources } from "./resource-view.js";

const api = globalThis.browser ?? globalThis.chrome;
const statusEl = document.getElementById("status-text");
const statusDetailEl = document.getElementById("status-detail");
const toggle = document.getElementById("toggle-enabled");
const captureStatusEl = document.getElementById("capture-status");
const skipNextBtn = document.getElementById("btn-skip-next");
const toggleSilent = document.getElementById("toggle-silent");
const toggleVideoGrab = document.getElementById("toggle-video-grab");
const quickSendPageBtn = document.getElementById("btn-quick-send-page");
const quickSendLinksBtn = document.getElementById("btn-quick-send-links");
const quickToggleDomainBtn = document.getElementById("btn-quick-toggle-domain");
const quickActionsMsgEl = document.getElementById("quick-actions-msg");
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
let activeTabInfo = { id: -1, url: "", incognito: false };
const resourcesKindEl = document.getElementById("resources-kind");
const resourcesSearchEl = document.getElementById("resources-search");
const resourcesRefreshBtn = document.getElementById("btn-resources-refresh");
const resourcesSendSelectedBtn = document.getElementById("btn-resources-send-selected");
const resourcesSummaryEl = document.getElementById("resources-summary");
const resourcesStatusEl = document.getElementById("resources-status");
const resourcesListEl = document.getElementById("resources-list");
let rawPageResources = [];
let pageResourcesIncognito = false;
const selectedResourceUrls = new Set();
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
  await refreshCaptureStatus(ok, toggle.checked);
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

async function refreshCaptureStatus(connected, enabled) {
  if (!captureStatusEl) return;
  let skipNext = false;
  try {
    const data = await api.storage.local.get(SKIP_NEXT_KEY);
    skipNext = data?.[SKIP_NEXT_KEY] === true;
  } catch {
  }
  captureStatusEl.textContent = captureStatusText({
    connected: Boolean(connected),
    enabled: enabled !== false,
    skipNext,
  });
}

toggle.addEventListener("change", async () => {
  const enabled = toggle.checked;
  await api.storage.local.set({ jyroxaEnabled: enabled });
  const local = await api.storage.local.get("jyroxaSettings");
  const merged = { ...(local.jyroxaSettings || {}), enabled };
  await api.storage.local.set({ jyroxaSettings: merged });
  const connected = connectionHealth.getStatus().state === "connected";
  await refreshCaptureStatus(connected, enabled);
});

skipNextBtn?.addEventListener("click", async () => {
  await api.storage.local.set({ [SKIP_NEXT_KEY]: true });
  const connected = connectionHealth.getStatus().state === "connected";
  await refreshCaptureStatus(connected, toggle.checked);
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
      activeTabInfo = { id: typeof tab.id === "number" ? tab.id : -1, url: tab.url || "", incognito: Boolean(tab.incognito) };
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

function formatResourceSummaryText(summary) {
  if (!summary || summary.total === 0) return "0 resources";
  const parts = [];
  if (summary.video > 0) parts.push(`${summary.video} video`);
  if (summary.audio > 0) parts.push(`${summary.audio} audio`);
  const streams = summary.hls + summary.dash;
  if (streams > 0) parts.push(`${streams} streams`);
  if (summary.other > 0) parts.push(`${summary.other} other`);
  const countLabel = `${summary.total} ${summary.total === 1 ? "resource" : "resources"}`;
  return parts.length > 0 ? `${countLabel} · ${parts.join(", ")}` : countLabel;
}

function updateSendSelectedState() {
  if (!resourcesSendSelectedBtn) return;
  resourcesSendSelectedBtn.disabled = selectedResourceUrls.size === 0 || pageResourcesIncognito;
}

async function sendSingleResource(item, buttonEl) {
  if (!resourcesStatusEl) return;
  if (buttonEl) buttonEl.disabled = true;
  resourcesStatusEl.textContent = "Sending…";
  resourcesStatusEl.className = "recapture-msg";
  try {
    const res = await api.runtime.sendMessage({
      type: "resource-view-send",
      entry: item,
      pageUrl: activeTabInfo.url,
      incognito: activeTabInfo.incognito,
    });
    if (res?.ok) {
      resourcesStatusEl.textContent = "Sent to Fetchlumo.";
      resourcesStatusEl.className = "recapture-msg ok";
    } else {
      resourcesStatusEl.textContent = res?.error || "Could not send resource to Fetchlumo.";
      resourcesStatusEl.className = "recapture-msg err";
    }
  } catch {
    resourcesStatusEl.textContent = "Could not communicate with Fetchlumo.";
    resourcesStatusEl.className = "recapture-msg err";
  } finally {
    if (buttonEl) buttonEl.disabled = false;
  }
}

function renderPageResources() {
  if (!resourcesListEl || !resourcesSummaryEl) return;
  while (resourcesListEl.firstChild) {
    resourcesListEl.removeChild(resourcesListEl.firstChild);
  }

  if (pageResourcesIncognito) {
    resourcesSummaryEl.textContent = "Page resources are not available in incognito tabs.";
    selectedResourceUrls.clear();
    updateSendSelectedState();
    return;
  }

  const kind = resourcesKindEl?.value || "all";
  const query = resourcesSearchEl?.value || "";
  const filtered = buildResourceList(rawPageResources, { kind, query });
  const summary = summarizeResources(filtered);
  resourcesSummaryEl.textContent = filtered.length === 0
    ? "No media resources detected on this page."
    : formatResourceSummaryText(summary);

  const visibleUrls = new Set(filtered.map((item) => item.url));
  for (const url of selectedResourceUrls) {
    if (!visibleUrls.has(url)) selectedResourceUrls.delete(url);
  }

  for (const item of filtered) {
    const li = document.createElement("li");
    li.className = "resource-item";

    const checkbox = document.createElement("input");
    checkbox.type = "checkbox";
    checkbox.checked = selectedResourceUrls.has(item.url);
    checkbox.setAttribute("aria-label", `Select ${item.label}`);
    checkbox.addEventListener("change", () => {
      if (checkbox.checked) selectedResourceUrls.add(item.url);
      else selectedResourceUrls.delete(item.url);
      updateSendSelectedState();
    });

    const main = document.createElement("div");
    main.className = "resource-main";

    const labelEl = document.createElement("span");
    labelEl.className = "resource-label";
    labelEl.textContent = item.label;

    const metaEl = document.createElement("span");
    metaEl.className = "resource-meta";
    const metaParts = [item.kind.toUpperCase()];
    if (item.sizeLabel) metaParts.push(item.sizeLabel);
    if (item.host) metaParts.push(item.host);
    metaEl.textContent = metaParts.join(" · ");

    main.appendChild(labelEl);
    main.appendChild(metaEl);

    const sendBtn = document.createElement("button");
    sendBtn.type = "button";
    sendBtn.className = "btn btn-sm";
    sendBtn.textContent = "Send";
    sendBtn.setAttribute("aria-label", `Send ${item.label} to Fetchlumo`);
    sendBtn.addEventListener("click", () => {
      void sendSingleResource(item, sendBtn);
    });

    li.appendChild(checkbox);
    li.appendChild(main);
    li.appendChild(sendBtn);
    resourcesListEl.appendChild(li);
  }

  updateSendSelectedState();
}

async function loadPageResources() {
  if (!resourcesSummaryEl) return;
  if (activeTabInfo.incognito) {
    rawPageResources = [];
    pageResourcesIncognito = true;
    renderPageResources();
    return;
  }
  if (activeTabInfo.id < 0) {
    rawPageResources = [];
    pageResourcesIncognito = false;
    renderPageResources();
    return;
  }
  try {
    const res = await api.runtime.sendMessage({
      type: "resource-view-list",
      tabId: activeTabInfo.id,
      incognito: activeTabInfo.incognito,
    });
    pageResourcesIncognito = Boolean(res?.incognito);
    rawPageResources = Array.isArray(res?.items) ? res.items : [];
  } catch {
    rawPageResources = [];
    pageResourcesIncognito = false;
  }
  renderPageResources();
}

if (resourcesKindEl) {
  resourcesKindEl.addEventListener("change", renderPageResources);
}
if (resourcesSearchEl) {
  resourcesSearchEl.addEventListener("input", renderPageResources);
}
if (resourcesRefreshBtn) {
  resourcesRefreshBtn.addEventListener("click", () => {
    void loadPageResources();
  });
}
if (resourcesSendSelectedBtn) {
  resourcesSendSelectedBtn.addEventListener("click", async () => {
    if (!resourcesStatusEl || selectedResourceUrls.size === 0) return;
    const kind = resourcesKindEl?.value || "all";
    const query = resourcesSearchEl?.value || "";
    const targets = buildResourceList(rawPageResources, { kind, query })
      .filter((item) => selectedResourceUrls.has(item.url));
    if (targets.length === 0) return;

    resourcesSendSelectedBtn.disabled = true;
    resourcesStatusEl.textContent = `Sending ${targets.length}…`;
    resourcesStatusEl.className = "recapture-msg";

    let succeeded = 0;
    let failed = 0;
    for (const item of targets) {
      try {
        const res = await api.runtime.sendMessage({
          type: "resource-view-send",
          entry: item,
          pageUrl: activeTabInfo.url,
          incognito: activeTabInfo.incognito,
        });
        if (res?.ok) succeeded += 1;
        else failed += 1;
      } catch {
        failed += 1;
      }
    }

    resourcesStatusEl.textContent = failed === 0
      ? `Sent ${succeeded} of ${targets.length} to Fetchlumo.`
      : `Sent ${succeeded} of ${targets.length} (${failed} failed).`;
    resourcesStatusEl.className = failed === 0 ? "recapture-msg ok" : "recapture-msg err";
    updateSendSelectedState();
  });
}

refreshBtn.addEventListener("click", () => {
  void refreshStatus();
  void refreshCapture(true);
});

void prefillActiveTabUrl().then(() => loadPageResources());
void refreshStatus();
void refreshCapture();
void initQuickActions();

function setQuickActionsMessage(text, kind) {
  if (!quickActionsMsgEl) return;
  quickActionsMsgEl.textContent = text;
  quickActionsMsgEl.className = kind ? `recapture-msg ${kind}` : "recapture-msg";
}

async function initQuickActions() {
  if (!quickSendPageBtn || !quickSendLinksBtn || !api.tabs?.query) return;
  let activeTab = null;
  try {
    const tabs = await api.tabs.query({ active: true, currentWindow: true });
    activeTab = tabs?.[0] ?? null;
  } catch {
    activeTab = null;
  }
  const urlCheck = validateManualUrl(activeTab?.url || "");
  if (!activeTab || activeTab.incognito || !urlCheck.ok) {
    quickSendPageBtn.disabled = true;
    quickSendLinksBtn.disabled = true;
    if (activeTab?.incognito) {
      setQuickActionsMessage("Incognito tabs are not supported.", "err");
    } else if (activeTab) {
      setQuickActionsMessage("Only HTTP/HTTPS pages are supported.", "err");
    }
    return;
  }

  let hostname = "";
  try {
    hostname = normalizeDomain(new URL(urlCheck.url).hostname);
  } catch {
    hostname = "";
  }

  if (quickToggleDomainBtn && hostname) {
    const updateDomainButton = (excludedDomains) => {
      const excluded = isDomainExcluded(hostname, excludedDomains);
      quickToggleDomainBtn.textContent = excluded
        ? `Resume capture on ${hostname}`
        : `Pause capture on ${hostname}`;
      quickToggleDomainBtn.hidden = false;
    };
    const stored = await api.storage.local.get(CAPTURE_POLICY_KEY);
    let policy = normalizeCapturePolicy(stored?.[CAPTURE_POLICY_KEY]);
    updateDomainButton(policy.excludedDomains);
    quickToggleDomainBtn.disabled = false;

    if (excludedDomainsEl) {
      excludedDomainsEl.addEventListener("input", () => {
        const draft = normalizeCapturePolicy({ excludedDomains: excludedDomainsEl.value });
        updateDomainButton(draft.excludedDomains);
      });
    }

    quickToggleDomainBtn.addEventListener("click", async () => {
      quickToggleDomainBtn.disabled = true;
      try {
        const latest = await api.storage.local.get(CAPTURE_POLICY_KEY);
        policy = normalizeCapturePolicy(latest?.[CAPTURE_POLICY_KEY]);
        const currentlyExcluded = isDomainExcluded(hostname, policy.excludedDomains);
        const nextDomains = currentlyExcluded
          ? policy.excludedDomains.filter((d) => d !== hostname)
          : [...policy.excludedDomains, hostname];
        const nextPolicy = normalizeCapturePolicy({
          ...policy,
          excludedDomains: nextDomains,
        });
        await api.storage.local.set({ [CAPTURE_POLICY_KEY]: nextPolicy });
        if (excludedDomainsEl) {
          excludedDomainsEl.value = nextPolicy.excludedDomains.join(", ");
        }
        updateDomainButton(nextPolicy.excludedDomains);
        const stillExcluded = isDomainExcluded(hostname, nextPolicy.excludedDomains);
        if (currentlyExcluded && stillExcluded) {
          const parent = nextPolicy.excludedDomains.find((d) => isDomainExcluded(hostname, [d]));
          setQuickActionsMessage(
            parent
              ? `Still paused via ${parent}. Remove ${parent} in Filters to resume.`
              : `Still paused by an excluded parent domain.`,
            "err",
          );
        } else {
          setQuickActionsMessage(
            stillExcluded
              ? `Capture paused on ${hostname}.`
              : `Capture resumed on ${hostname}.`,
            "ok",
          );
        }
      } catch {
        setQuickActionsMessage("Could not update site capture setting.", "err");
      } finally {
        updateDomainButton(policy.excludedDomains);
        quickToggleDomainBtn.disabled = false;
      }
    });
  }

  const runQuickAction = async (type, successText) => {
    quickSendPageBtn.disabled = true;
    quickSendLinksBtn.disabled = true;
    setQuickActionsMessage("Sending…", "");
    try {
      const res = await api.runtime.sendMessage({
        type,
        tabId: activeTab.id,
        incognito: Boolean(activeTab.incognito),
      });
      if (res?.ok) {
        setQuickActionsMessage(successText, "ok");
      } else {
        setQuickActionsMessage(res?.error || "Could not send to Fetchlumo.", "err");
      }
    } catch {
      setQuickActionsMessage("Could not communicate with Fetchlumo.", "err");
    } finally {
      quickSendPageBtn.disabled = false;
      quickSendLinksBtn.disabled = false;
    }
  };

  quickSendPageBtn.addEventListener("click", () => {
    void runQuickAction("quick-action-send-page", "Page sent to Fetchlumo.");
  });
  quickSendLinksBtn.addEventListener("click", () => {
    void runQuickAction("quick-action-send-all-links", "Links sent to Fetchlumo.");
  });
  quickSendPageBtn.disabled = false;
  quickSendLinksBtn.disabled = false;
}

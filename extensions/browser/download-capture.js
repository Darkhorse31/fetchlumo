const PREFIX = "jyroxa.capture.v1.";
const CAPTURE_STATES = new Set(["unknown", "prepared", "armed", "committed", "aborted", "expired"]);
const TERMINAL = new Set(["committed", "aborted", "expired"]);
const RETAIN_MS = 7 * 24 * 60 * 60 * 1000;

const hex = (bytes) => Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

async function hash(value) {
  const bytes = new TextEncoder().encode(value);
  return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));
}

export function createDownloadCapture(api, sendNative) {
  const busy = new Set();
  const storage = api.storage.local;
  const save = (key, record) => storage.set({ [key]: record });

  async function send(record, action, data = {}) {
    const reply = await sendNative({
      type: "capture_v1",
      request_id: record.id,
      action,
      ...data,
    });
    if (
      reply?.ok !== true || reply.protocol !== 1 || reply.request_id !== record.id ||
      !CAPTURE_STATES.has(reply.state) ||
      (reply.state === "committed" && !(Number.isSafeInteger(reply.task_id) && reply.task_id > 0))
    ) {
      return null;
    }
    return reply.state;
  }

  async function currentDownload(record) {
    const [entry] = await api.downloads.search({ id: record.downloadId });
    return entry?.startTime === record.startTime && !entry.incognito ? entry : null;
  }

  async function finish(key, record, state) {
    await save(key, { ...record, phase: "resolved", outcome: state, resolvedAt: Date.now() });
  }

  async function abort(key, record) {
    // Save the decision before sending it. A repeated recovery only sends ABORT.
    const pending = { ...record, phase: "aborting" };
    await save(key, pending);
    const state = await send(pending, "abort");
    if (TERMINAL.has(state) || state === "unknown") await finish(key, pending, state);
  }

  async function commit(key, record, state) {
    // A lost ACK is resolved by STATUS and the original request ID.
    if (state === "armed") {
      state = await send(record, "commit") ?? await send(record, "status");
    }
    if (state === "committed") await finish(key, record, state);
    return state === "committed";
  }

  function notify(record, text) {
    try {
      const notice = api.notifications?.create(record.id, {
        type: "basic",
        title: "Fetchlumo download handoff",
        iconUrl: "icons/icon-128.png",
        message: text,
      });
      notice?.catch(() => {});
    } catch {}
  }

  async function capture(item, source, stillEnabled) {
    if (item.incognito || !Number.isSafeInteger(item.id) || !item.startTime) return;
    const browserKey = await hash(JSON.stringify([item.id, item.startTime]));
    const key = PREFIX + browserKey;
    if (busy.has(key)) return;
    busy.add(key);
    let record;
    try {
      if ((await storage.get(key))[key]) return;
      const fingerprint = await hash(JSON.stringify(source));
      record = {
        version: 1,
        id: hex(crypto.getRandomValues(new Uint8Array(32))),
        downloadId: item.id,
        startTime: item.startTime,
        fingerprint,
        phase: "preparing",
      };
      await save(key, record);
      let state = await send(record, "prepare", {
        source: { ...source, browser_key: browserKey },
      }) ?? await send(record, "status");
      if (state !== "prepared" || !(await stillEnabled())) {
        await abort(key, record);
        return;
      }

      // ARM keeps this reservation available during cancellation and across restarts.
      state = await send(record, "arm") ?? await send(record, "status");
      const before = await currentDownload(record);
      if (state !== "armed" || before?.state !== "in_progress" ||
          before.paused || before.danger !== "safe" ||
          ![source.url, source.final_url].includes(before.finalUrl || before.url) || !(await stillEnabled())) {
        await abort(key, record);
        return;
      }
      record = { ...record, phase: "cancelling" };
      await save(key, record);

      let cancelled = false;
      try {
        await api.downloads.cancel(item.id);
        cancelled = true;
      } catch {}
      const after = await currentDownload(record);
      if (after?.state === "complete" || (!cancelled && after?.state === "in_progress")) {
        await abort(key, record);
        return;
      }
      if (!cancelled || after?.state !== "interrupted" || after.error !== "USER_CANCELED" ||
          after.canResume !== false) {
        notify(record, "Check your browser downloads and open the Fetchlumo extension to review this handoff.");
        return;
      }

      record = { ...record, phase: "cancelled" };
      await save(key, record);
      if (!(await commit(key, record, "armed"))) {
        notify(record, "The browser download was cancelled. Open the Fetchlumo extension and refresh the connection to retry.");
      } else {
        try { await api.downloads.erase({ id: item.id }); } catch {}
      }
    } catch {
      if (record?.phase === "cancelling" || record?.phase === "cancelled") {
        notify(record, "Open the Fetchlumo extension to review the pending handoff.");
      }
    } finally {
      busy.delete(key);
    }
  }

  async function recover(key, record) {
    if (busy.has(key)) return;
    busy.add(key);
    try {
      if (record.phase === "resolved") {
        if (Date.now() - record.resolvedAt >= RETAIN_MS) await storage.remove(key);
        return;
      }
      const state = await send(record, "status");
      if (state === "committed") {
        await finish(key, record, state);
      } else if (record.phase === "cancelled") {
        if (await commit(key, record, state)) {
          try { await api.downloads.erase({ id: record.downloadId }); } catch {}
        }
      } else if (record.phase === "cancelling") {
        // A crash can hide whether cancel() succeeded or the user cancelled it.
        // A completed browser download is conclusive. Other states need review.
        const entry = await currentDownload(record);
        if (entry?.state === "complete") await abort(key, record);
      } else if (record.phase === "preparing" || record.phase === "aborting") {
        await abort(key, record);
      }
    } finally {
      busy.delete(key);
    }
  }

  async function reconcile() {
    const records = Object.entries(await storage.get(null));
    for (const [key, record] of records) {
      if (!key.startsWith(PREFIX) || record?.version !== 1) continue;
      // Storage errors for one download should not prevent other recoveries.
      try { await recover(key, record); } catch {}
    }
    return pending();
  }

  async function pending() {
    const records = Object.entries(await storage.get(null));
    return records
      .filter(([key, record]) => key.startsWith(PREFIX) && record?.version === 1)
      .map(([, record]) => record.phase)
      .filter((phase) => phase === "cancelling" || phase === "cancelled");
  }

  return { capture, reconcile, pending };
}

import {
  api,
  copyToClipboard,
  openFolder,
  openDownloadedFile,
  type BackendProgressEvent,
  type DownloadView,
  type FileCategory,
  type TaskStatus,
} from "./api";
import {
  basenameFromUrl,
  extractHost,
  extractProtocol,
  fmtBytes,
  fmtDuration,
  fmtEta,
  fmtSpeed,
  formatDownloadError,
  getCategoryIcon,
  getFileCategory,
} from "./formatters";
import { icons } from "./icons";
import { displaySourceUrl, remainingTime } from "./sources";
import { videoProgressText } from "./video-progress";
import { showToast } from "./toast";

const compactSize = (value: number) => fmtBytes(value, 1).replace(".0 ", " ");

export interface DownloadCardCallbacks {
  onSelect: (id: number, selected: boolean, shiftKey: boolean) => void;
  onContextMenu: (e: MouseEvent, view: DownloadView) => void;
  onChanged: () => void;
  onRemove?: (id: number) => void;
}

const STATUS_ICONS: Record<string, (size?: number) => string> = {
  downloading: icons.download,
  running: icons.download,
  connecting: icons.wifi,
  paused: icons.pause,
  retrying: icons.retry,
  verifying: icons.shield,
  completed: icons.checkCircle,
  failed: icons.alertCircle,
  cancelled: icons.cancel,
  queued: icons.clock,
};

export class DownloadCard {
  public readonly id: number;
  public root: HTMLElement;
  private view: DownloadView;
  private callbacks: DownloadCardCallbacks;

  // Smoothing & Metrics
  private smoothedSpeed = 0;
  private smoothedEta: number | null = null;
  private avgSpeedBps: number | null = null;
  private elapsedSecs = 0;
  private lastProgressTimestamp: number = Date.now();
  private activeConnections: number;
  private resumable: boolean | null = null;
  private serverHost = "—";
  private protocol = "—";

  // Selection state
  private isSelected = false;

  // Optimistic UI states
  private isPausing = false;
  private isResuming = false;
  private isCancelling = false;
  private isRetrying = false;

  // UI state
  private isExpanded = false;

  // DOM node references
  private checkbox!: HTMLInputElement;
  private iconContainer!: HTMLElement;
  private filenameEl!: HTMLElement;
  private statusPill!: HTMLElement;
  private categoryPill!: HTMLElement;
  private progressFill!: HTMLElement;
  private pctText!: HTMLElement;
  private sizeText!: HTMLElement;
  private speedText!: HTMLElement;
  private etaText!: HTMLElement;
  private elapsedText!: HTMLElement;
  private connText!: HTMLElement;
  private resumableBadge!: HTMLElement;
  private btnPause!: HTMLButtonElement;
  private btnResume!: HTMLButtonElement;
  private btnCancel!: HTMLButtonElement;
  private btnRetry!: HTMLButtonElement;
  private btnToggleDetails!: HTMLButtonElement;
  private detailsPanel!: HTMLElement;
  private segBarsContainer!: HTMLElement;
  private segListContainer!: HTMLElement;
  private hostValueEl!: HTMLElement;
  private protoValueEl!: HTMLElement;
  private urlValueEl!: HTMLElement;
  private checksumValueEl!: HTMLElement;
  private checksumRow!: HTMLElement;
  private errorBox!: HTMLElement;
  private pathTextEl!: HTMLElement;
  private summaryEl!: HTMLElement;

  constructor(view: DownloadView, callbacks: DownloadCardCallbacks) {
    this.id = view.id;
    this.view = { ...view };
    this.callbacks = callbacks;
    this.activeConnections = view.connections;
    this.smoothedSpeed = view.speed_bps;
    this.smoothedEta = view.video_progress?.eta_secs ?? null;

    if (view.urls.length > 0) {
      this.serverHost = extractHost(view.urls[0]);
      this.protocol = extractProtocol(view.urls[0]);
    }

    this.root = document.createElement("article");
    this.root.className = "dl-card";
    this.root.dataset.id = String(view.id);
    this.root.tabIndex = 0;

    this.buildDom();
    this.updateDom();
  }

  private buildDom() {
    this.root.innerHTML = `
      <div class="dl-main-row">
        <div class="dl-name-cell">
          <div class="dl-check-col">
            <input type="checkbox" class="form-checkbox dl-select-checkbox" data-slot="checkbox" aria-label="Select download item" />
          </div>
          <div class="dl-icon-col" data-slot="icon"></div>
          <div class="dl-content-col">
            <span class="dl-name" data-slot="name" title="${this.escapeHtml(this.view.filename)}"></span>
            <div class="dl-summary" data-slot="summary"></div>
          </div>
        </div>

        <div class="dl-progress-row">
          <div class="progress-track" role="progressbar" aria-valuenow="0" aria-valuemin="0" aria-valuemax="100">
            <span class="progress-fill" data-slot="progress-fill"></span>
          </div>
          <span class="progress-pct" data-slot="pct">0%</span>
        </div>

        <div class="dl-status-cell"><span class="status-pill" data-slot="status"></span></div>
        <span class="stat-item stat-size" data-slot="size">0 B</span>
        <span class="stat-item stat-speed" data-slot="speed">—</span>
        <span class="stat-item stat-eta" data-slot="eta">—</span>

        <div class="dl-actions-col">
          <button type="button" class="btn-icon btn-pause" data-slot="btn-pause" title="Pause download" aria-label="Pause download">
            ${icons.pause(16)}
          </button>
          <button type="button" class="btn-icon btn-resume" data-slot="btn-resume" title="Resume download" aria-label="Resume download">
            ${icons.play(16)}
          </button>
          <button type="button" class="btn-icon btn-retry" data-slot="btn-retry" title="Retry download" aria-label="Retry download">
            ${icons.retry(16)}
          </button>
          <button type="button" class="btn-icon btn-quick-open hidden" title="Open downloaded file" aria-label="Open downloaded file">${icons.play(16)}</button>
          <button type="button" class="btn-icon btn-quick-folder" title="Open containing folder" aria-label="Open containing folder">${icons.folder(16)}</button>
          <button type="button" class="btn-icon btn-remove" data-slot="btn-remove" title="Remove download" aria-label="Remove download">${icons.trash(16)}</button>
          <button type="button" class="btn-icon btn-details-toggle" data-slot="btn-toggle" title="Show details" aria-label="Show details" aria-expanded="false">${icons.chevronDown(16)}</button>
        </div>
      </div>

      <div class="dl-details-panel hidden" data-slot="details-panel">
        <div class="detail-transfer-stats">
          <div class="dl-stats-row">
            <span class="category-pill" data-slot="category"></span>
            <span class="stat-item stat-elapsed" data-slot="elapsed">0s</span>
            <span class="stat-divider">·</span>
            <span class="stat-item stat-conn" data-slot="conn">8 conns</span>
            <span class="stat-divider">·</span>
            <span class="badge-resumable" data-slot="resumable">Resumable</span>
            <button type="button" class="btn-mini btn-cancel" data-slot="btn-cancel" title="Cancel download" aria-label="Cancel download">
              ${icons.cancel(14)} Cancel download
            </button>
          </div>
        </div>
        <div class="details-section">
          <div class="details-section-header">
            <span class="details-section-title">Segment Progress</span>
            <span class="details-section-badge" data-slot="seg-count">0 segments</span>
          </div>
          <div class="seg-visualizer-bar" data-slot="seg-bars"></div>
          <div class="seg-grid" data-slot="seg-list"></div>
        </div>

        <div class="details-section meta-grid">
          <div class="meta-item">
            <span class="meta-label">${icons.server(13)} Server Host</span>
            <span class="meta-value" data-slot="server-val">—</span>
          </div>
          <div class="meta-item">
            <span class="meta-label">${icons.zap(13)} Protocol</span>
            <span class="meta-value" data-slot="proto-val">—</span>
          </div>
          <div class="meta-item full-width">
            <span class="meta-label">${icons.link(13)} Source URL</span>
            <div class="meta-value-row">
              <span class="meta-value code url-text" data-slot="url-val">—</span>
              <button type="button" class="btn-mini btn-copy-url" title="Copy URL">${icons.copy(13)} Copy</button>
            </div>
          </div>
          <div class="meta-item full-width">
            <span class="meta-label">${icons.folder(13)} Save Location</span>
            <div class="meta-value-row">
              <span class="meta-value code path-text" data-slot="path-val"></span>
              <div class="meta-actions">
                <button type="button" class="btn-mini btn-open-file" title="Open file">${icons.play(13)} Open file</button>
                <button type="button" class="btn-mini btn-open-folder" title="Open containing folder">
                  ${icons.folder(13)} Open folder
                </button>
                <button type="button" class="btn-mini btn-copy-path" title="Copy file path">
                  ${icons.copy(13)} Copy path
                </button>
              </div>
            </div>
          </div>
          <div class="meta-item full-width checksum-row" data-slot="checksum-row">
            <span class="meta-label">${icons.shield(13)} Checksum</span>
            <div class="meta-value-row">
              <span class="meta-value code" data-slot="checksum-val">—</span>
              <button type="button" class="btn-mini btn-copy-checksum" title="Copy checksum">${icons.copy(13)} Copy</button>
            </div>
          </div>
          <div class="meta-error-box hidden" data-slot="error-box">
            ${icons.alertCircle(15)}
            <span class="error-text"></span>
            <button type="button" class="btn-mini btn-retry-error" title="Retry download">${icons.retry(13)} Retry</button>
          </div>
        </div>
      </div>
    `;

    // Cache element references
    this.checkbox = this.root.querySelector('[data-slot="checkbox"]')!;
    this.iconContainer = this.root.querySelector('[data-slot="icon"]')!;
    this.filenameEl = this.root.querySelector('[data-slot="name"]')!;
    this.categoryPill = this.root.querySelector('[data-slot="category"]')!;
    this.statusPill = this.root.querySelector('[data-slot="status"]')!;
    this.progressFill = this.root.querySelector('[data-slot="progress-fill"]')!;
    this.pctText = this.root.querySelector('[data-slot="pct"]')!;
    this.sizeText = this.root.querySelector('[data-slot="size"]')!;
    this.speedText = this.root.querySelector('[data-slot="speed"]')!;
    this.etaText = this.root.querySelector('[data-slot="eta"]')!;
    this.elapsedText = this.root.querySelector('[data-slot="elapsed"]')!;
    this.connText = this.root.querySelector('[data-slot="conn"]')!;
    this.resumableBadge = this.root.querySelector('[data-slot="resumable"]')!;
    this.btnPause = this.root.querySelector('[data-slot="btn-pause"]')!;
    this.btnResume = this.root.querySelector('[data-slot="btn-resume"]')!;
    this.btnRetry = this.root.querySelector('[data-slot="btn-retry"]')!;
    this.btnCancel = this.root.querySelector('[data-slot="btn-cancel"]')!;
    this.btnToggleDetails = this.root.querySelector('[data-slot="btn-toggle"]')!;
    this.detailsPanel = this.root.querySelector('[data-slot="details-panel"]')!;
    this.segBarsContainer = this.root.querySelector('[data-slot="seg-bars"]')!;
    this.segListContainer = this.root.querySelector('[data-slot="seg-list"]')!;
    this.hostValueEl = this.root.querySelector('[data-slot="server-val"]')!;
    this.protoValueEl = this.root.querySelector('[data-slot="proto-val"]')!;
    this.urlValueEl = this.root.querySelector('[data-slot="url-val"]')!;
    this.checksumValueEl = this.root.querySelector('[data-slot="checksum-val"]')!;
    this.checksumRow = this.root.querySelector('[data-slot="checksum-row"]')!;
    this.errorBox = this.root.querySelector('[data-slot="error-box"]')!;
    this.pathTextEl = this.root.querySelector('[data-slot="path-val"]')!;
    this.summaryEl = this.root.querySelector('[data-slot="summary"]')!;

    this.root.querySelector('[data-slot="btn-remove"]')!.addEventListener("click", () => {
      this.callbacks.onRemove?.(this.id);
    });
    this.root.querySelector(".btn-quick-folder")!.addEventListener("click", () => {
      (this.root.querySelector(".btn-open-folder") as HTMLButtonElement).click();
    });
    this.root.querySelector(".btn-quick-open")!.addEventListener("click", () => {
      (this.root.querySelector(".btn-open-file") as HTMLButtonElement).click();
    });

    this.wireListeners();
  }

  private wireListeners() {
    this.root.addEventListener("click", e => {
      if ((e.target as HTMLElement).closest("button, input, a, .dl-details-panel")) return;
      this.setSelected(!this.isSelected);
      this.callbacks.onSelect(this.id, this.isSelected, e.shiftKey);
    });
    // Checkbox selection
    this.checkbox.addEventListener("click", (e) => {
      e.stopPropagation();
      const shift = (e as MouseEvent).shiftKey;
      this.isSelected = this.checkbox.checked;
      this.root.classList.toggle("selected", this.isSelected);
      this.callbacks.onSelect(this.id, this.isSelected, shift);
    });

    // Right-click context menu
    this.root.addEventListener("contextmenu", (e) => {
      e.preventDefault();
      this.callbacks.onContextMenu(e, this.view);
    });

    // Optimistic Pause
    this.btnPause.addEventListener("click", async () => {
      if (this.isPausing) return;
      this.isPausing = true;
      this.btnPause.disabled = true;
      this.btnPause.title = "Pausing...";
      this.updateStatusPill("paused", "Pausing...");
      try {
        await api.pauseDownload(this.id);
      } catch (e) {
        console.error("Pause failed:", e);
        showToast({ title: "Could not pause download", message: String(e), type: "error" });
      } finally {
        this.isPausing = false;
        this.updateDom();
      }
    });

    // Optimistic Resume
    this.btnResume.addEventListener("click", async () => {
      if (this.isResuming) return;
      this.isResuming = true;
      this.btnResume.disabled = true;
      this.btnResume.title = "Resuming...";
      this.updateStatusPill("running", "Resuming...");
      try {
        await api.resumeDownload(this.id);
      } catch (e) {
        console.error("Resume failed:", e);
        showToast({ title: "Could not resume download", message: String(e), type: "error" });
      } finally {
        this.isResuming = false;
        this.updateDom();
      }
    });

    // Optimistic Retry
    const handleRetry = async () => {
      if (this.isRetrying) return;
      this.isRetrying = true;
      this.btnRetry.disabled = true;
      this.btnRetry.title = "Retrying...";
      this.updateStatusPill("connecting", "Retrying...");
      try {
        await api.retryDownload(this.id);
        this.callbacks.onChanged();
      } catch (e) {
        console.error("Retry failed:", e);
        showToast(`Retry failed: ${e}`);
      } finally {
        this.isRetrying = false;
        this.updateDom();
      }
    };

    this.btnRetry.addEventListener("click", handleRetry);

    const btnRetryError = this.root.querySelector(".btn-retry-error") as HTMLButtonElement;
    if (btnRetryError) {
      btnRetryError.addEventListener("click", handleRetry);
    }

    // Optimistic Cancel
    this.btnCancel.addEventListener("click", async () => {
      if (this.isCancelling) return;
      this.isCancelling = true;
      this.btnCancel.disabled = true;
      this.btnCancel.title = "Cancelling...";
      this.updateStatusPill("cancelled", "Cancelling...");
      try {
        await api.cancelDownload(this.id);
      } catch (e) {
        console.error("Cancel failed:", e);
        showToast({ title: "Could not cancel download", message: String(e), type: "error" });
      } finally {
        this.isCancelling = false;
        this.updateDom();
      }
    });

    // Toggle Details
    this.btnToggleDetails.addEventListener("click", () => {
      this.setExpanded(!this.isExpanded);
    });

    // Open Folder
    const btnOpenFolder = this.root.querySelector(".btn-open-folder") as HTMLButtonElement;
    if (btnOpenFolder) {
      btnOpenFolder.addEventListener("click", async () => {
        const ok = await openFolder(this.view.output);
        if (!ok) {
          await copyToClipboard(this.view.output);
          showToast("Saved path copied to clipboard");
        }
      });
    }

    // Open File
    const btnOpenFile = this.root.querySelector(".btn-open-file") as HTMLButtonElement;
    if (btnOpenFile) {
      btnOpenFile.addEventListener("click", async () => {
        const ok = await openDownloadedFile(this.view.output);
        if (!ok) {
          showToast("Could not open file (may still be downloading)");
        }
      });
    }

    // Copy Path
    const btnCopyPath = this.root.querySelector(".btn-copy-path") as HTMLButtonElement;
    if (btnCopyPath) {
      btnCopyPath.addEventListener("click", async () => {
        await copyToClipboard(this.view.output);
        showToast("Path copied to clipboard");
      });
    }

    // Copy URL
    const btnCopyUrl = this.root.querySelector(".btn-copy-url") as HTMLButtonElement;
    if (btnCopyUrl) {
      btnCopyUrl.addEventListener("click", async () => {
        const url = this.view.urls[0] || "";
        if (url) {
          await copyToClipboard(url);
          showToast("URL copied to clipboard");
        }
      });
    }

    // Copy Checksum
    const btnCopyChecksum = this.root.querySelector(".btn-copy-checksum") as HTMLButtonElement;
    if (btnCopyChecksum) {
      btnCopyChecksum.addEventListener("click", async () => {
        const hash = this.view.sha256 || this.view.md5 || "";
        if (hash) {
          await copyToClipboard(hash);
          showToast("Checksum copied to clipboard");
        }
      });
    }
  }

  public setSelected(selected: boolean) {
    this.isSelected = selected;
    this.checkbox.checked = selected;
    this.root.classList.toggle("selected", selected);
  }

  public getIsSelected(): boolean {
    return this.isSelected;
  }

  public isTorrent(): boolean {
    return this.view.kind === "torrent" || this.view.urls.some(url => /^magnet:/i.test(url) || /\.torrent(?:[?#]|$)/i.test(url));
  }

  public setExpanded(expanded: boolean) {
    this.isExpanded = expanded;
    this.detailsPanel.classList.toggle("hidden", !expanded);
    this.btnToggleDetails.setAttribute("aria-expanded", String(expanded));
    this.btnToggleDetails.innerHTML = expanded ? icons.chevronUp(16) : icons.chevronDown(16);
    this.btnToggleDetails.title = expanded ? "Hide details" : "Show details";
    this.btnToggleDetails.setAttribute("aria-label", this.btnToggleDetails.title);

    if (expanded) {
      this.renderSegments();
    }
  }

  public updateView(newView: DownloadView) {
    this.view = { ...newView };
    if (this.view.video_progress) {
      this.smoothedSpeed = this.view.video_progress.speed_bps;
      this.smoothedEta = this.view.video_progress.eta_secs;
    }
    if (!this.serverHost || this.serverHost === "—") {
      this.serverHost = extractHost(this.view.urls[0]);
    }
    if (!this.protocol || this.protocol === "—") {
      this.protocol = extractProtocol(this.view.urls[0]);
    }
    this.updateDom();
  }

  public applyProgressEvent(ev: BackendProgressEvent) {
    const now = Date.now();
    const dt = Math.max(0.001, (now - this.lastProgressTimestamp) / 1000);
    this.lastProgressTimestamp = now;

    if (ev.type === "video_progress" && ev.progress) {
      const p = ev.progress;
      this.view.video_progress = p;
      this.view.downloaded = p.downloaded;
      this.view.total = p.total ?? undefined;
      this.view.speed_bps = p.speed_bps;
      this.smoothedSpeed = p.speed_bps;
      this.smoothedEta = p.eta_secs;
      this.view.status = "downloading";
    } else if (ev.type === "started") {
      if (ev.total_size !== undefined) this.view.total = ev.total_size;
      if (ev.connections !== undefined) {
        this.view.connections = ev.connections;
        this.activeConnections = ev.connections;
      }
      if (ev.supports_ranges !== undefined) this.resumable = ev.supports_ranges;
      this.view.status = "downloading";
    } else if (ev.type === "progress") {
      if (ev.downloaded !== undefined) this.view.downloaded = ev.downloaded;
      if (ev.total !== undefined) this.view.total = ev.total;

      // Speed with Exponential Moving Average (alpha = 0.25)
      const currentBps = ev.speed_bps ?? 0;
      this.view.speed_bps = currentBps;
      if (this.smoothedSpeed === 0) {
        this.smoothedSpeed = currentBps;
      } else {
        this.smoothedSpeed = 0.25 * currentBps + 0.75 * this.smoothedSpeed;
      }

      // Backend provided ETA or frontend fallback
      if (ev.eta_secs !== undefined && ev.eta_secs !== null) {
        if (this.smoothedEta === null) {
          this.smoothedEta = ev.eta_secs;
        } else {
          this.smoothedEta = 0.25 * ev.eta_secs + 0.75 * this.smoothedEta;
        }
      } else {
        const total = this.view.total ?? 0;
        const remaining = Math.max(0, total - this.view.downloaded);
        if (total > 0 && this.smoothedSpeed > 500 && remaining > 0) {
          const rawEta = remaining / this.smoothedSpeed;
          this.smoothedEta =
            this.smoothedEta === null
              ? rawEta
              : 0.2 * rawEta + 0.8 * this.smoothedEta;
        } else if (this.view.status === "completed" || this.view.status === "done") {
          this.smoothedEta = 0;
        } else {
          this.smoothedEta = null;
        }
      }

      // Average speed
      if (ev.avg_speed_bps !== undefined) {
        this.avgSpeedBps = ev.avg_speed_bps;
      }

      // Elapsed time
      if (ev.elapsed_secs !== undefined) {
        this.elapsedSecs = ev.elapsed_secs;
      } else if (this.view.status === "running" || this.view.status === "downloading") {
        this.elapsedSecs += dt;
      }

      // Active connections
      if (ev.active_connections !== undefined) {
        this.activeConnections = ev.active_connections;
      } else if (ev.connections !== undefined) {
        this.activeConnections = ev.connections;
      }

      // Resumable
      if (ev.resumable !== undefined) {
        this.resumable = ev.resumable;
      }

      // Server & Protocol
      if (ev.server) this.serverHost = ev.server;
      if (ev.protocol) this.protocol = ev.protocol;

      // Segments snapshot
      if (ev.segments) {
        this.view.segments = ev.segments;
      }

      // Status override from backend event
      if (ev.status) {
        this.view.status = ev.status as TaskStatus;
      } else {
        this.view.status = "downloading";
      }
    } else if (ev.type === "segment_progress" && ev.index !== undefined) {
      const seg = this.view.segments.find((s) => s.index === ev.index);
      if (seg) {
        seg.downloaded = ev.current ?? seg.downloaded;
      } else if (ev.start !== undefined && ev.end !== undefined) {
        this.view.segments.push({
          index: ev.index,
          start: ev.start,
          end: ev.end,
          downloaded: ev.current ?? 0,
        });
        this.view.segments.sort((a, b) => a.index - b.index);
      }
    } else if (ev.type === "connections_changed") {
      if (ev.count !== undefined) {
        this.activeConnections = ev.count;
        this.view.connections = ev.count;
      }
    } else if (ev.type === "retrying") {
      this.view.status = "retrying";
      if (ev.error) this.view.error = `Retrying (attempt ${ev.attempt ?? 1}): ${ev.error}`;
    } else if (ev.type === "completed") {
      this.view.video_progress = undefined;
      this.view.status = "completed";
      this.view.downloaded = ev.total_size ?? this.view.downloaded;
      this.view.total = ev.total_size ?? this.view.total;
      this.view.speed_bps = 0;
      this.smoothedSpeed = 0;
      this.smoothedEta = 0;
      if (ev.elapsed_secs !== undefined) this.elapsedSecs = ev.elapsed_secs;
      if (ev.average_bps !== undefined) this.avgSpeedBps = ev.average_bps;
    } else if (ev.type === "failed") {
      this.view.video_progress = undefined;
      this.view.status = "failed";
      this.view.error =
        formatDownloadError(ev.error) ?? ev.error ?? "Download failed";
      this.view.speed_bps = 0;
      this.smoothedSpeed = 0;
      this.smoothedEta = null;
    }

    this.updateDom();
  }

  public updateDom() {
    const d = this.view;
    this.root.dataset.status = d.status;
    this.root.setAttribute("aria-label", `${d.filename}, ${d.status}`);

    // File category and icon
    const cat = getFileCategory(d.filename);
    this.iconContainer.innerHTML = this.isTorrent() ? icons.network(20) : getCategoryIcon(cat, 20);
    this.iconContainer.className = `dl-icon-col cat-${cat.toLowerCase()}`;

    // Category pill
    this.categoryPill.textContent = cat;
    this.categoryPill.className = `category-pill cat-${cat.toLowerCase()}`;

    // Filename
    this.filenameEl.textContent = d.filename || basenameFromUrl(d.urls[0] || "");
    this.checkbox.setAttribute("aria-label", `Select ${this.filenameEl.textContent}`);

    // Status Pill
    this.applyStatusPill();

    // Progress bar & percentage
    const total = d.total ?? 0;
    const downloaded = d.downloaded ?? 0;
    let pct = 0;
    if (total > 0) {
      pct = Math.min(100, Math.max(0, (downloaded / total) * 100));
    } else if (d.status === "completed" || d.status === "done") {
      pct = 100;
    }

    this.progressFill.style.width = `${pct.toFixed(1)}%`;
    this.pctText.textContent = total > 0 ? `${pct.toFixed(1)}%` : d.status === "completed" ? "100%" : "—";
    const progressTrack = this.root.querySelector(".progress-track");
    progressTrack?.toggleAttribute("aria-busy", !!d.video_progress && d.video_progress.phase !== "downloading");
    if (total > 0 || d.status === "completed" || d.status === "done") progressTrack?.setAttribute("aria-valuenow", pct.toFixed(0));
    else progressTrack?.removeAttribute("aria-valuenow");

    // Size stats
    this.sizeText.textContent = total > 0 ? fmtBytes(total) : downloaded > 0 ? fmtBytes(downloaded) : "—";

    // Speed stats (current + average)
    const isRunning =
      d.status === "running" ||
      d.status === "downloading" ||
      d.status === "starting" ||
      d.status === "connecting";

    const eta = this.smoothedEta ?? (total > downloaded && this.smoothedSpeed > 0 ? (total - downloaded) / this.smoothedSpeed : null);
    const size = `${compactSize(downloaded)}${total > 0 ? ` of ${compactSize(total)}` : " downloaded"}`;
    this.summaryEl.textContent = isRunning ? `${size}, ${remainingTime(eta)}`
      : d.status === "completed" || d.status === "done" ? "Completed"
      : d.status === "failed" ? `Download failed. ${formatDownloadError(d.error) || "Show details to retry."}`
      : `${this.statusPill.textContent} · ${size}`;
    if (isRunning && d.video_progress) {
      const text = videoProgressText(d.video_progress, compactSize, remainingTime);
      this.summaryEl.textContent = text.summary;
      this.pctText.textContent = text.percent;
      if (d.video_progress.total_is_estimate && total > 0) this.sizeText.textContent = `~${fmtBytes(total)}`;
      this.sizeText.title = text.size;
    } else {
      this.sizeText.title = size;
    }
    this.summaryEl.title = this.summaryEl.textContent ?? "";
    this.root.querySelector(".btn-quick-open")!.classList.toggle("hidden", d.status !== "completed" && d.status !== "done");
    this.speedText.classList.toggle("idle", !isRunning);

    if (isRunning && this.smoothedSpeed > 0) {
      this.speedText.textContent = fmtSpeed(this.smoothedSpeed);
    } else if (d.status_note && isRunning) {
      this.speedText.textContent = d.status_note;
    } else if (isRunning) {
      this.speedText.textContent = "0 B/s";
    } else {
      this.speedText.textContent = "—";
    }
    this.speedText.title = this.speedText.textContent ?? "";

    // ETA
    if (isRunning) {
      const etaValue = this.smoothedEta ?? (d.video_progress ? null : eta);
      this.etaText.textContent = fmtEta(etaValue).replace(/ left$/, "");
    } else {
      this.etaText.textContent = "—";
    }

    // Elapsed time
    this.elapsedText.textContent = `${fmtDuration(this.elapsedSecs)} elapsed${this.avgSpeedBps ? ` · avg ${fmtSpeed(this.avgSpeedBps)}` : ""}`;

    // Connections count
    if (d.video_progress) {
      this.connText.textContent = "Video transfer";
    } else if (d.kind === "torrent") {
      const peers = d.torrent_peers ?? 0;
      const seeds = d.torrent_seeds ?? 0;
      const ratio = d.torrent_ratio;
      const ratioStr = ratio != null ? ` · ratio ${ratio.toFixed(2)}` : "";
      this.connText.textContent = `peers ${peers} · seeds ${seeds}${ratioStr}`;
    } else {
      const connCount = this.activeConnections || d.connections || 8;
      this.connText.textContent = d.connections_auto
        ? `${connCount} conn (auto)`
        : `${connCount} conn`;
    }

    // Resumable badge
    const isResumable = this.resumable ?? (d.segments.length > 1 || (total > 0 && downloaded > 0));
    this.resumableBadge.textContent = isResumable ? "Resumable" : "Non-resumable";
    this.resumableBadge.className = isResumable ? "badge-resumable yes" : "badge-resumable no";

    // Path display
    this.pathTextEl.textContent = d.output;
    this.pathTextEl.title = d.output;

    // Action button states (respecting optimistic locks)
    if (!this.isPausing && !this.isResuming && !this.isCancelling && !this.isRetrying) {
      const canPause = isRunning;
      const canResume = d.status === "paused";
      const canRetry = d.status === "failed" || d.status === "cancelled";
      const canCancel = d.status !== "completed" && d.status !== "done" && d.status !== "cancelled";

      this.btnPause.classList.toggle("hidden", !canPause);
      this.btnPause.disabled = !canPause;

      this.btnResume.classList.toggle("hidden", !canResume);
      this.btnResume.disabled = !canResume;

      this.btnRetry.classList.toggle("hidden", !canRetry);
      this.btnRetry.disabled = !canRetry;

      this.btnCancel.disabled = !canCancel;
      this.btnCancel.title = canCancel ? "Cancel download" : "Already finished";
    }

    // Details panel metadata
    this.hostValueEl.textContent = this.serverHost || "—";
    this.protoValueEl.textContent = this.protocol || "—";
    const visibleUrl = displaySourceUrl(d.urls[0] || "");
    this.urlValueEl.textContent = visibleUrl || "—";
    this.urlValueEl.title = visibleUrl;

    // Checksums
    const hash = d.sha256 ? `SHA-256: ${d.sha256}` : d.md5 ? `MD5: ${d.md5}` : "";
    if (hash) {
      this.checksumRow.classList.remove("hidden");
      this.checksumValueEl.textContent = hash;
    } else {
      this.checksumRow.classList.add("hidden");
    }

    // Error box
    if (d.error) {
      this.errorBox.classList.remove("hidden");
      const errText = this.errorBox.querySelector(".error-text");
      const displayErr = formatDownloadError(d.error) ?? d.error;
      if (errText) errText.textContent = displayErr;
    } else {
      this.errorBox.classList.add("hidden");
    }

    // Re-render segments if details panel is open
    if (this.isExpanded) {
      this.renderSegments();
    }
  }

  private applyStatusPill() {
    const rawStatus = (this.view.status || "queued").toLowerCase();
    let display = rawStatus;
    let colorClass = "queued";

    switch (rawStatus) {
      case "running":
      case "downloading":
        display = "Downloading";
        colorClass = "downloading";
        break;
      case "connecting":
      case "starting":
        display = "Connecting";
        colorClass = "connecting";
        break;
      case "paused":
        display = "Paused";
        colorClass = "paused";
        break;
      case "retrying":
        display = "Retrying";
        colorClass = "retrying";
        break;
      case "verifying":
        display = "Verifying";
        colorClass = "verifying";
        break;
      case "completed":
      case "done":
        display = "Completed";
        colorClass = "completed";
        break;
      case "failed":
        display = "Failed";
        colorClass = "failed";
        break;
      case "cancelled":
        display = "Cancelled";
        colorClass = "cancelled";
        break;
      default:
        display = "Scheduled";
        colorClass = "queued";
    }

    this.updateStatusPill(colorClass, display);
  }

  private updateStatusPill(colorClass: string, text: string) {
    this.statusPill.className = `status-pill ${colorClass}`;
    this.statusPill.innerHTML = (STATUS_ICONS[colorClass] ?? icons.clock)(16);
    this.statusPill.append(text);
  }

  private renderSegments() {
    const segs = this.view.segments;
    const countBadge = this.root.querySelector('[data-slot="seg-count"]');
    if (countBadge) {
      countBadge.textContent = `${segs.length} segment${segs.length === 1 ? "" : "s"}`;
    }

    if (!segs || segs.length === 0) {
      this.segBarsContainer.innerHTML = `
        <div class="seg-empty-hint">Segment data available when download starts with active workers</div>
      `;
      this.segListContainer.innerHTML = "";
      return;
    }

    const total = this.view.total ?? 0;
    let barHtml = "";
    let gridHtml = "";

    segs.forEach((seg) => {
      const segLen = Math.max(1, seg.end - seg.start);
      const segPct = Math.min(100, Math.max(0, (seg.downloaded / segLen) * 100));
      const widthPct = total > 0 ? Math.max(1, (segLen / total) * 100) : 100 / segs.length;

      barHtml += `
        <div class="seg-bar-track" style="width: ${widthPct}%" title="Segment #${seg.index + 1}: ${segPct.toFixed(1)}% (${fmtBytes(seg.downloaded)} / ${fmtBytes(segLen)})">
          <span class="seg-bar-fill" style="width: ${segPct}%"></span>
        </div>
      `;

      gridHtml += `
        <div class="seg-card">
          <div class="seg-card-header">
            <span class="seg-title">Seg #${seg.index + 1}</span>
            <span class="seg-pct">${segPct.toFixed(1)}%</span>
          </div>
          <div class="seg-track-mini">
            <span class="seg-fill-mini" style="width: ${segPct}%"></span>
          </div>
          <div class="seg-range">
            ${fmtBytes(seg.downloaded)} / ${fmtBytes(segLen)}
          </div>
        </div>
      `;
    });

    this.segBarsContainer.innerHTML = barHtml;
    this.segListContainer.innerHTML = gridHtml;
  }

  public getRawSpeed(): number {
    return this.smoothedSpeed;
  }

  public getStatus(): TaskStatus {
    return this.view.status;
  }

  public getCategory(): FileCategory {
    return getFileCategory(this.view.filename);
  }

  public getView(): DownloadView {
    return this.view;
  }

  public getFilename(): string {
    return this.view.filename || basenameFromUrl(this.view.urls[0] || "");
  }

  public getTotalSize(): number {
    return this.view.total ?? 0;
  }

  public getProgressPct(): number {
    const total = this.view.total ?? 0;
    if (total <= 0) {
      return this.view.status === "completed" || this.view.status === "done" ? 100 : 0;
    }
    return (this.view.downloaded / total) * 100;
  }

  private escapeHtml(str: string): string {
    return (str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#039;");
  }
}

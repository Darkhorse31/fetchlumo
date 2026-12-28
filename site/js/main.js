(function () {
  var STORAGE = "fetchlumo-site-theme";
  var LEGACY_STORAGE = "jyroxa-site-theme";

  function storedTheme() {
    try {
      var v = localStorage.getItem(STORAGE);
      if (v === "light" || v === "dark") return v;
      var legacy = localStorage.getItem(LEGACY_STORAGE);
      if (legacy === "light" || legacy === "dark") {
        localStorage.setItem(STORAGE, legacy);
        localStorage.removeItem(LEGACY_STORAGE);
        return legacy;
      }
    } catch (_) {}
    return null;
  }

  function currentTheme() {
    var t = document.documentElement.getAttribute("data-theme");
    if (t === "light" || t === "dark") return t;
    return storedTheme() || "dark";
  }

  function syncToggleButton() {
    var btn = document.querySelector("[data-theme-toggle]");
    if (!btn) return;
    var t = currentTheme();
    var next = t === "light" ? "dark" : "light";
    btn.setAttribute("aria-pressed", t === "light" ? "true" : "false");
    btn.textContent = next === "light" ? "Light" : "Dark";
    btn.setAttribute("aria-label", "Switch to " + next + " theme");
  }

  function applyTheme(theme, persist) {
    document.documentElement.setAttribute("data-theme", theme);
    if (persist) {
      try {
        localStorage.setItem(STORAGE, theme);
      } catch (_) {}
    }
    syncToggleButton();
  }

  var toggle = document.querySelector("[data-theme-toggle]");
  if (toggle) {
    toggle.addEventListener("click", function () {
      var next = currentTheme() === "light" ? "dark" : "light";
      applyTheme(next, true);
    });
  }

  applyTheme(currentTheme(), false);

  var navToggle = document.querySelector("[data-nav-toggle]");
  var nav = document.querySelector("[data-site-nav]");
  if (navToggle && nav) {
    navToggle.addEventListener("click", function () {
      var open = nav.classList.toggle("is-open");
      navToggle.setAttribute("aria-expanded", open ? "true" : "false");
    });
  }
})();

  var stageBtns = document.querySelectorAll("[data-stage]");
  var stageTag = document.getElementById("showcase-detail-tag");
  var stageTitle = document.getElementById("showcase-detail-title");
  var stageBody = document.getElementById("showcase-detail-body");
  var stageMeta = document.getElementById("showcase-detail-meta");

  var stages = [
    {
      tag: "STAGE 01 // RANGE PARTITIONING",
      title: "Deterministic byte-range partitioning",
      body: "Before opening parallel connections, Fetchlumo probes range support and divides the target file into contiguous byte intervals. Each lane tracks its own start, cursor, durable offset, and end.",
      meta: "INVARIANT: sum(lane.end - lane.start) == Content-Length"
    },
    {
      tag: "STAGE 02 // PARALLEL STREAMS",
      title: "Concurrent HTTP range lanes",
      body: "Each lane opens an independent HTTP range request and streams incoming chunks directly to its assigned offset in the pre-allocated file map.",
      meta: "CONFIG: 1-16 adaptive streams per download"
    },
    {
      tag: "STAGE 03 // WORK-STEALING",
      title: "Tail-latency rebalancing",
      body: "When a fast lane finishes its assigned interval early, it inspects the slowest active lane and steals the tail half of its remaining uncompleted range.",
      meta: "EFFECT: eliminates single-slow-connection tail stalls"
    },
    {
      tag: "STAGE 04 // ATOMIC CHECKPOINT",
      title: "Crash-safe .jxstate & restart recovery",
      body: "Durable offsets flush periodically via write-temp -> fsync -> atomic rename to .jxstate, rotating the previous generation to .jxstate.bak. On restart, only uncheckpointed in-flight bytes are dropped.",
      meta: "SAFETY: zero corrupt partial ranges on power loss"
    },
    {
      tag: "STAGE 05 // STITCH & VERIFY",
      title: "Coverage verification & cleanup",
      body: "Once every lane reaches its end offset, Fetchlumo verifies contiguous byte coverage (plus optional MD5/SHA-256 checksums) and removes temporary .jxstate files.",
      meta: "STATUS: Coverage verified"
    }
  ];

  var showcaseCanvas = document.getElementById("showcase-diagram-canvas");
  var activeShowcaseStage = 0;
  var showcasePhase = 0;
  var showcaseReduced = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  function showcaseColors() {
    var isLight = document.documentElement.getAttribute("data-theme") === "light";
    if (isLight) {
      return {
        bg: "#f1f4f8",
        panel: "#ffffff",
        border: "rgba(8, 11, 20, 0.14)",
        track: "#dde3ec",
        text: "#080b14",
        muted: "#4a5568",
        accent: "#007b83",
        durable: "#047857",
        stolen: "#b45309",
        danger: "#b91c1c"
      };
    }
    return {
      bg: "#090d16",
      panel: "#111827",
      border: "rgba(255, 255, 255, 0.12)",
      track: "#1e293b",
      text: "#f1f5f9",
      muted: "#94a3b8",
      accent: "#00d4e0",
      durable: "#10b981",
      stolen: "#f59e0b",
      danger: "#ef4444"
    };
  }

  function drawShowcaseDiagram() {
    if (!showcaseCanvas) return;
    var ctx = showcaseCanvas.getContext("2d");
    if (!ctx) return;

    var rect = showcaseCanvas.getBoundingClientRect();
    var w = Math.max(260, Math.round(rect.width || 520));
    var h = w < 380 ? 190 : 210;
    var dpr = Math.min(window.devicePixelRatio || 1, 2);
    if (showcaseCanvas.width !== w * dpr || showcaseCanvas.height !== h * dpr) {
      showcaseCanvas.width = w * dpr;
      showcaseCanvas.height = h * dpr;
    }

    var c = showcaseColors();
    var compact = w < 380;
    var pad = compact ? 12 : 18;
    var palette = ["#00b4d8", "#10b981", "#38bdf8", "#a78bfa"];

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, w, h);
    ctx.fillStyle = c.bg;
    ctx.fillRect(0, 0, w, h);

    if (activeShowcaseStage === 0) {
      var barY = 76;
      var barH = 34;
      var barW = w - pad * 2;
      ctx.fillStyle = c.muted;
      ctx.font = "10px monospace";
      ctx.textAlign = "left";
      ctx.fillText("CONTENT-LENGTH: 64 MiB (4 CONTIGUOUS RANGES)", pad, barY - 12);
      for (var i = 0; i < 4; i++) {
        var x = pad + (barW / 4) * i;
        var segW = barW / 4 - 2;
        ctx.fillStyle = palette[i];
        ctx.globalAlpha = 0.24;
        ctx.fillRect(x, barY, segW, barH);
        ctx.globalAlpha = 1;
        ctx.strokeStyle = palette[i];
        ctx.strokeRect(x, barY, segW, barH);
        ctx.fillStyle = c.text;
        ctx.font = "600 10px monospace";
        ctx.textAlign = "center";
        ctx.fillText("S" + (i + 1) + " [" + (i * 16) + "-" + ((i + 1) * 16) + "M]", x + segW / 2, barY + 21);
      }
      ctx.fillStyle = c.muted;
      ctx.font = "10px monospace";
      ctx.textAlign = "left";
      ctx.fillText("0 MiB", pad, barY + barH + 18);
      ctx.textAlign = "right";
      ctx.fillText("64 MiB", w - pad, barY + barH + 18);
    } else if (activeShowcaseStage === 1) {
      var srcW = compact ? 44 : 62;
      var laneX = pad + srcW + 26;
      var laneW = w - laneX - pad;
      ctx.fillStyle = c.panel;
      ctx.strokeStyle = c.border;
      ctx.fillRect(pad, 36, srcW, 130);
      ctx.strokeRect(pad, 36, srcW, 130);
      ctx.fillStyle = c.accent;
      ctx.font = "600 10px monospace";
      ctx.textAlign = "center";
      ctx.fillText("ORIGIN", pad + srcW / 2, 98);
      ctx.fillStyle = c.muted;
      ctx.fillText("HTTPS", pad + srcW / 2, 114);
      var pcts = [0.78, 0.62, 0.86, 0.52];
      for (var j = 0; j < 4; j++) {
        var ly = 44 + j * 32;
        ctx.strokeStyle = c.border;
        ctx.beginPath();
        ctx.moveTo(pad + srcW, ly + 8);
        ctx.lineTo(laneX, ly + 8);
        ctx.stroke();
        var pkt = ((showcasePhase + j * 0.25) % 1) * (laneX - pad - srcW - 6);
        ctx.fillStyle = palette[j];
        ctx.fillRect(pad + srcW + pkt, ly + 6.5, 5, 3);
        ctx.fillStyle = c.track;
        ctx.fillRect(laneX, ly, laneW, 16);
        ctx.fillStyle = palette[j];
        ctx.fillRect(laneX, ly, laneW * pcts[j], 16);
        ctx.fillStyle = c.muted;
        ctx.font = "9px monospace";
        ctx.textAlign = "right";
        ctx.fillText("S" + (j + 1), laneX - 4, ly + 11);
      }
    } else if (activeShowcaseStage === 2) {
      var sLeft = pad + 28;
      var sW = w - sLeft - pad;
      var rows = [
        { label: "S1", pct: 1.0, color: palette[0], note: "done -> steals S4 tail" },
        { label: "S2", pct: 0.72, color: palette[1], note: "" },
        { label: "S3", pct: 0.68, color: palette[2], note: "" },
        { label: "S4", pct: 0.35, color: palette[3], note: "slow" }
      ];
      for (var k = 0; k < 4; k++) {
        var ry = 36 + k * 34;
        ctx.fillStyle = c.muted;
        ctx.font = "10px monospace";
        ctx.textAlign = "right";
        ctx.fillText(rows[k].label, sLeft - 6, ry + 13);
        ctx.fillStyle = c.track;
        ctx.fillRect(sLeft, ry, sW, 18);
        ctx.fillStyle = rows[k].color;
        ctx.fillRect(sLeft, ry, sW * rows[k].pct, 18);
        if (k === 3) {
          ctx.fillStyle = c.stolen;
          ctx.fillRect(sLeft + sW * 0.68, ry, sW * 0.32, 18);
        }
      }
      ctx.save();
      ctx.strokeStyle = c.stolen;
      ctx.lineWidth = 2;
      ctx.setLineDash([4, 3]);
      ctx.beginPath();
      ctx.moveTo(sLeft + sW * 0.85, 54);
      ctx.lineTo(sLeft + sW * 0.85, 138);
      ctx.stroke();
      ctx.restore();
      ctx.fillStyle = c.stolen;
      ctx.font = "600 10px monospace";
      ctx.textAlign = "left";
      ctx.fillText("WORK-STEAL: S1 takes tail half of S4", sLeft, 184);
    } else if (activeShowcaseStage === 3) {
      var mapW = w - pad * 2;
      ctx.fillStyle = c.muted;
      ctx.font = "10px monospace";
      ctx.textAlign = "left";
      ctx.fillText("DURABLE CHECKPOINT vs IN-FLIGHT", pad, 38);
      ctx.fillStyle = c.track;
      ctx.fillRect(pad, 48, mapW, 24);
      ctx.fillStyle = c.durable;
      ctx.fillRect(pad, 48, mapW * 0.68, 24);
      ctx.fillStyle = c.danger;
      ctx.globalAlpha = 0.7;
      ctx.fillRect(pad + mapW * 0.68, 48, mapW * 0.14, 24);
      ctx.globalAlpha = 1;
      var pulse = 0.4 + 0.6 * Math.abs(Math.sin(showcasePhase * Math.PI * 2));
      ctx.strokeStyle = c.accent;
      ctx.globalAlpha = pulse;
      ctx.lineWidth = 2;
      ctx.beginPath();
      ctx.moveTo(pad + mapW * 0.34, 72);
      ctx.lineTo(pad + mapW * 0.34, 114);
      ctx.stroke();
      ctx.globalAlpha = 1;
      var boxW = Math.min(220, mapW * 0.56);
      ctx.fillStyle = c.panel;
      ctx.strokeStyle = c.accent;
      ctx.fillRect(pad, 114, boxW, 34);
      ctx.strokeRect(pad, 114, boxW, 34);
      ctx.fillStyle = c.text;
      ctx.font = "10px monospace";
      ctx.fillText(".jxstate (tmp -> sync -> rename)", pad + 10, 135);
      ctx.fillStyle = c.muted;
      ctx.fillText("On restart: drop red in-flight, resume at 68%", pad, 174);
    } else {
      var fW = w - pad * 2;
      ctx.fillStyle = c.durable;
      ctx.fillRect(pad, 58, fW, 30);
      ctx.fillStyle = "#ffffff";
      ctx.font = "600 11px monospace";
      ctx.textAlign = "center";
      ctx.fillText("64 / 64 MiB // CONTIGUOUS COVERAGE VERIFIED", pad + fW / 2, 77);
      ctx.fillStyle = c.panel;
      ctx.strokeStyle = c.durable;
      ctx.fillRect(pad, 110, fW, 34);
      ctx.strokeRect(pad, 110, fW, 34);
      ctx.fillStyle = c.durable;
      ctx.font = "600 10px monospace";
      ctx.fillText("SHA-256 MATCH  |  .jxstate CLEANED UP", pad + fW / 2, 131);
    }

    ctx.restore();
  }

  function tickShowcase() {
    if (!showcaseCanvas) return;
    showcasePhase = (showcasePhase + 0.015) % 1;
    drawShowcaseDiagram();
    if (!showcaseReduced) {
      requestAnimationFrame(tickShowcase);
    }
  }

  if (showcaseCanvas) {
    drawShowcaseDiagram();
    if (!showcaseReduced) {
      requestAnimationFrame(tickShowcase);
    }
    window.addEventListener("resize", drawShowcaseDiagram);
  }

  if (stageBtns.length && stageTag && stageTitle && stageBody && stageMeta) {
    stageBtns.forEach(function (btn) {
      btn.addEventListener("click", function () {
        var idx = parseInt(btn.getAttribute("data-stage"), 10) || 0;
        activeShowcaseStage = idx;
        drawShowcaseDiagram();
        stageBtns.forEach(function (b) {
          b.classList.remove("is-active");
          b.setAttribute("aria-selected", "false");
        });
        btn.classList.add("is-active");
        btn.setAttribute("aria-selected", "true");
        var s = stages[idx] || stages[0];
        stageTag.textContent = s.tag;
        stageTitle.textContent = s.title;
        stageBody.textContent = s.body;
        stageMeta.textContent = s.meta;
        if (window.FetchlumoSim && typeof window.FetchlumoSim.setStage === "function") {
          window.FetchlumoSim.setStage(idx);
        }
      });
    });
  }

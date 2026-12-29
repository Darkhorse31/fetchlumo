(function () {
  "use strict";

  var motionQuery = window.matchMedia("(prefers-reduced-motion: reduce)");
  var $ = function (sel, root) { return (root || document).querySelector(sel); };
  var $$ = function (sel, root) { return Array.prototype.slice.call((root || document).querySelectorAll(sel)); };
  var onChange = function (mq, fn) {
    if (mq.addEventListener) mq.addEventListener("change", fn);
    else mq.addListener(fn);
  };

  /* ------------------------------------------------------------------ */
  /* Hero illustration: adaptive streams assembling one file             */
  /* ------------------------------------------------------------------ */

  var INK = "#080b14", CYAN = "#00e6f0", TEAL = "#006b75", PAPER = "#f8fafc";

  var T = { join: 2.0, steal: 5.4, help: 6.5, end: 9.6, merge: 11.0, merged: 12.3, fade: 15.0, total: 15.6 };
  var HELPER = 1, SLOW = 3;
  var SLOW_AT_HELP = 0.4;
  var SPLIT = SLOW_AT_HELP + (1 - SLOW_AT_HELP) / 2;

  var lanes = [
    { start: 0.0, end: T.end, wobble: 0.35 },
    { start: 0.3, end: T.steal, wobble: 0.2 },
    { start: T.join, end: T.end, wobble: -0.4 },
    { start: T.join + 0.45, end: T.end, wobble: 0 },
    { start: T.join + 1.0, end: T.end, wobble: 0.45 }
  ];

  function clamp(v) { return v < 0 ? 0 : v > 1 ? 1 : v; }
  function span(t, a, b) { return clamp((t - a) / (b - a)); }
  function lerp(a, b, k) { return a + (b - a) * k; }
  function ease(k) { return k < 0.5 ? 4 * k * k * k : 1 - Math.pow(-2 * k + 2, 3) / 2; }

  function laneProgress(i, t) {
    var l = lanes[i];
    if (i === SLOW) {
      return t < T.help
        ? SLOW_AT_HELP * span(t, l.start, T.help)
        : lerp(SLOW_AT_HELP, SPLIT, span(t, T.help, T.end));
    }
    var k = span(t, l.start, l.end);
    return k + (l.wobble * Math.sin(Math.PI * k)) / Math.PI * 0.5;
  }

  function phaseAt(t) {
    if (t < T.join) return 0;
    if (t < T.steal) return 1;
    if (t < T.end) return 2;
    return 3;
  }

  function initStreams() {
    var root = $("[data-streams]");
    var canvas = $("[data-streams-canvas]");
    if (!root || !canvas || !canvas.getContext) return;
    var ctx = canvas.getContext("2d");
    var toggle = $("[data-streams-toggle]");
    var phases = $$("[data-phase]");

    var W = 0, H = 0, g = null;
    var time = 0, last = 0, raf = 0, shown = -1;
    var visible = !("IntersectionObserver" in window);
    var userPaused = false;

    function layout() {
      var rect = canvas.getBoundingClientRect();
      var dpr = Math.min(window.devicePixelRatio || 1, 2);
      W = rect.width; H = rect.height;
      canvas.width = Math.round(W * dpr);
      canvas.height = Math.round(H * dpr);
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

      var compact = W < 640;
      var top = compact ? 10 : 12, bottom = H - 4;
      var row = (bottom - top) / lanes.length;
      var frame = compact ? 6 : 10;
      var blockH = Math.round(Math.min(bottom - top - frame * 2 - 8, compact ? 104 : 200));
      var blockW = Math.round(Math.min(blockH / 1.28, W * (compact ? 0.22 : 0.13)));
      blockH = Math.round(blockW * 1.28);
      var gap = compact ? 40 : Math.round(Math.min(200, W * 0.155));
      var x0 = compact ? 1 : 2;
      var segs = compact ? 16 : 32;
      var avail = W - x0 - gap - blockW - frame - 2;
      if (compact) segs = Math.max(10, Math.min(16, 2 * Math.round(avail / 28)));
      var pitch = avail / segs;
      var blockX = Math.round(W - blockW - frame - 1);
      var blockY = Math.round((top + bottom) / 2 - blockH / 2);
      var small = blockW < 100;
      var inset = small ? 8 : 14;
      var fold = small ? 14 : 24;
      var segH = 2 * Math.round(Math.max(7, Math.min(9, row * 0.19)));
      g = {
        compact: compact, small: small, x0: x0, x1: x0 + avail, segs: segs, pitch: pitch, gap: gap,
        gapX: pitch > 12 ? 3 : 2, rail: compact || row < 44 ? 6 : 8,
        row: row, top: top, segH: segH, frame: frame,
        bx: blockX, by: blockY, bw: blockW, bh: blockH, inset: inset, fold: fold
      };
    }

    /* Blend a colour toward the paper background. */
    function mix(hex, k) {
      var a = parseInt(hex.slice(1), 16), b = parseInt(PAPER.slice(1), 16);
      var ch = function (sh) { return Math.round(lerp((a >> sh) & 255, (b >> sh) & 255, k)); };
      return "rgb(" + ch(16) + "," + ch(8) + "," + ch(0) + ")";
    }

    function laneY(i) { return Math.round(g.top + g.row * (i + 0.6)); }
    function xAt(p) { return lerp(g.x0, g.x1, p); }
    function quant(p) { return Math.round(p * g.segs) / g.segs; }
    function bandBox(i, seam) {
      var y0 = g.by + g.fold + g.inset * 0.6;
      var h = (g.by + g.bh - g.inset - y0) / lanes.length;
      var s = seam === undefined ? g.gapX / 2 : seam;
      return { x: g.bx + g.inset, y: y0 + h * i + s, w: g.bw - g.inset * 2, h: h - s * 2 };
    }

    function seg(index, y, color, outline, close) {
      var gapX = g.gapX * (1 - (close || 0));
      var x = g.x0 + index * g.pitch, top = y - g.segH / 2;
      var w = g.pitch - gapX;
      ctx.fillStyle = color;
      ctx.fillRect(x, top, w, g.segH);
      if (outline && !close) {
        ctx.strokeStyle = outline;
        ctx.lineWidth = 1;
        ctx.strokeRect(x + 0.5, top + 0.5, w - 1, g.segH - 1);
      }
    }

    function fillRange(from, to, y, color, outline, close) {
      var a = Math.round(from * g.segs), b = Math.round(to * g.segs);
      if (close === 1) {
        ctx.fillStyle = color;
        ctx.fillRect(g.x0 + a * g.pitch, y - g.segH / 2, (b - a) * g.pitch + 1, g.segH);
        return;
      }
      for (var s = a; s < b; s++) seg(s, y, color, outline, close);
    }

    /* Segments travelling along a thin rail above the lane, into its cursor. */
    function inflow(i, fromX, toX, y, t, color, speed) {
      var len = toX - fromX;
      if (len < 6) return;
      var ry = y - g.segH / 2 - g.rail;
      ctx.fillStyle = "rgba(8,11,20,0.14)";
      ctx.fillRect(fromX, ry, len, 1);
      var spacing = g.compact ? 40 : 72;
      var offset = (t * speed + i * 29) % spacing;
      ctx.fillStyle = color;
      for (var d = offset; d < len; d += spacing) {
        ctx.fillRect(fromX + d, ry - 1, Math.min(g.compact ? 7 : 12, len - d), 3);
      }
    }

    function cursor(x, y) {
      ctx.fillStyle = INK;
      ctx.fillRect(Math.round(x) - 1, y - g.segH / 2 - g.rail - 1, 2, g.segH + g.rail + 4);
    }

    function bezier(i) {
      var b = bandBox(i);
      var ax = g.x1, ay = laneY(i), bx = g.bx, by = b.y + b.h / 2, m = (bx - ax) * 0.55;
      return [ax, ay, ax + m, ay, bx - m, by, bx, by];
    }
    function bezAt(p, k) {
      var u = 1 - k;
      var f = function (o) { return u * u * u * p[o] + 3 * u * u * k * p[o + 2] + 3 * u * k * k * p[o + 4] + k * k * k * p[o + 6]; };
      return [f(0), f(1)];
    }
    function curve(p, k) {
      ctx.beginPath();
      ctx.moveTo(p[0], p[1]);
      if (k >= 1) ctx.bezierCurveTo(p[2], p[3], p[4], p[5], p[6], p[7]);
      else for (var s = 1; s <= 32; s++) { var q = bezAt(p, (k * s) / 32); ctx.lineTo(q[0], q[1]); }
      ctx.stroke();
    }

    function blockPath() {
      var x = g.bx + 0.5, y = g.by + 0.5, w = g.bw - 1, h = g.bh - 1, f = g.fold;
      ctx.beginPath();
      ctx.moveTo(x, y); ctx.lineTo(x + w - f, y); ctx.lineTo(x + w, y + f); ctx.lineTo(x + w, y + h); ctx.lineTo(x, y + h); ctx.closePath();
    }

    /* Route from the finished helper lane to the tail of the slowest lane. */
    function helpRoute() {
      var yh = laneY(HELPER), ys = laneY(SLOW);
      var gx = g.x1 + (g.compact ? 10 : 24);
      var tipY = ys - g.segH / 2;
      var midY = tipY - g.rail - 0.25;
      var tx = Math.round(xAt(quant(SPLIT))) - 1;
      return [[g.x1, yh], [gx, yh], [gx, midY], [tx, midY], [tx, tipY]];
    }
    function partial(pts, k) {
      var lens = [], total = 0, i;
      for (i = 1; i < pts.length; i++) { var l = Math.hypot(pts[i][0] - pts[i - 1][0], pts[i][1] - pts[i - 1][1]); lens.push(l); total += l; }
      var left = total * k, end = pts[0];
      ctx.beginPath();
      ctx.moveTo(end[0], end[1]);
      for (i = 1; i < pts.length && left > 0; i++) {
        var f = Math.min(1, left / lens[i - 1]);
        end = [lerp(pts[i - 1][0], pts[i][0], f), lerp(pts[i - 1][1], pts[i][1], f)];
        ctx.lineTo(end[0], end[1]);
        left -= lens[i - 1];
      }
      ctx.stroke();
      return end;
    }

    /* Square registration corners that settle around the finished file. */
    function corners(k) {
      var m = lerp(g.frame * 0.3, g.frame, k);
      var L = g.small ? 7 : 12;
      var x0 = Math.round(g.bx - m) + 0.5, y0 = Math.round(g.by - m) + 0.5;
      var x1 = Math.min(W - 1, Math.round(g.bx + g.bw + m)) - 0.5, y1 = Math.round(g.by + g.bh + m) - 0.5;
      ctx.beginPath();
      [[x0, y0, 1, 1], [x1, y0, -1, 1], [x1, y1, -1, -1], [x0, y1, 1, -1]].forEach(function (c) {
        ctx.moveTo(c[0] + c[2] * L, c[1]); ctx.lineTo(c[0], c[1]); ctx.lineTo(c[0], c[1] + c[3] * L);
      });
      ctx.stroke();
    }

    function draw(t) {
      if (!g || !W) return;
      ctx.clearRect(0, 0, W, H);
      var lock = ease(span(t, T.end + 0.1, T.end + 0.5));
      var flow = span(t, T.end + 0.4, T.merge);
      var converge = ease(span(t, T.end + 0.4, T.end + 1.1));
      var stitch = ease(span(t, T.merge - 0.1, T.merge + 0.3));
      var seal = ease(span(t, T.merge + 0.25, T.merge + 0.75));
      var check = span(t, T.merge + 0.7, T.merged);
      var settle = 1 - Math.pow(1 - span(t, T.merge + 0.55, T.merged), 3);
      var fade = t > T.fade ? 1 - span(t, T.fade, T.total) : 1;
      var half = g.segH / 2;

      /* Ruler */
      ctx.fillStyle = "rgba(8,11,20,0.32)";
      for (var r = 0; r <= g.segs; r++) {
        var major = g.segs % 4 === 0 ? r % (g.segs / 4) === 0 : r % (g.segs / 2) === 0;
        var rx = Math.round(g.x0 + r * g.pitch - (r === g.segs ? g.gapX : 0));
        ctx.fillRect(rx, major ? 0 : 4, 1, major ? 9 : 5);
      }

      /* Resting tracks */
      for (var i = 0; i < lanes.length; i++) {
        var y = laneY(i), s;
        ctx.fillStyle = "rgba(8,11,20,0.045)";
        ctx.fillRect(g.x0, y - half, g.x1 - g.x0 - g.gapX, g.segH);
        ctx.fillStyle = "rgba(8,11,20,0.16)";
        ctx.fillRect(g.x0, y + half - 1, g.x1 - g.x0 - g.gapX, 1);
        ctx.strokeStyle = "rgba(8,11,20,0.18)";
        ctx.lineWidth = 1;
        curve(bezier(i), 1);
      }

      blockPath();
      ctx.fillStyle = "#fff";
      ctx.fill();
      for (i = 0; i < lanes.length; i++) {
        var b = bandBox(i);
        ctx.fillStyle = "rgba(8,11,20,0.08)";
        ctx.fillRect(b.x, b.y, b.w, b.h);
      }

      ctx.globalAlpha = fade;

      var shared = lerp(SPLIT, 1, span(t, T.help, T.end));
      /* Lanes recede as the file assembles; opaque tones avoid overlap seams. */
      var recede = ease(flow) * 0.38;
      var tone = function (hex) { return recede ? mix(hex, recede) : hex; };

      for (i = 0; i < lanes.length; i++) {
        var l = lanes[i];
        y = laneY(i);
        if (t < l.start) continue;
        var p = laneProgress(i, t);
        var limit = i === SLOW ? SPLIT : 1;
        var active = p < limit;
        var isHelper = i === HELPER;
        var color = isHelper ? TEAL : INK;
        var q = quant(p);
        var tailA = Math.round(SPLIT * g.segs);
        var tailOn = i === SLOW && t >= T.help - 0.3;

        /* Pending segment slots */
        var open = span(t, l.start, l.start + 0.4);
        if (!lock) {
          for (s = Math.round(p * g.segs); s < g.segs; s++) {
            var inTail = tailOn && s >= tailA;
            ctx.globalAlpha = fade * (inTail ? 1 : open);
            seg(s, y, inTail ? "rgba(0,230,240,0.22)" : "rgba(8,11,20,0.09)", inTail ? "rgba(0,107,117,0.55)" : null);
          }
        }

        fillRange(0, p, y, tone(color), null, lock);

        if (active) {
          var speed = i === SLOW ? 34 : isHelper ? 150 : 105;
          inflow(i, g.x0, xAt(q), y, t, color, speed);
          cursor(xAt(q), y);
        }

        if (tailOn) {
          fillRange(SPLIT, shared, y, tone(CYAN), TEAL, lock);
          if (lock > 0) {
            ctx.strokeStyle = tone(TEAL);
            ctx.lineWidth = 1;
            ctx.strokeRect(xAt(quant(SPLIT)) + 0.5, y - half + 0.5, (g.x1 - xAt(quant(SPLIT))) - g.gapX * (1 - lock) - 1, g.segH - 1);
          }
          if (lock < 1) {
            ctx.fillStyle = TEAL;
            ctx.fillRect(Math.round(xAt(quant(SPLIT))) - 2, y - half - 2, 2, g.segH + 5);
          }
          if (t >= T.help && shared < 1) cursor(xAt(quant(shared)), y);
        }

        /* Convergence lines */
        var path = bezier(i), k, pt;
        if (converge > 0) {
          ctx.globalAlpha = fade * lerp(1, 0.45, seal);
          ctx.strokeStyle = color;
          ctx.lineWidth = g.compact ? 1.5 : lerp(2.5, 1.5, seal);
          curve(path, converge);
          ctx.globalAlpha = fade;
          /* Packets travel from each lane into its band in the file. */
          for (k = 0; k < 4; k++) {
            var u = (flow - k * 0.12) / 0.6;
            if (u <= 0 || u >= 1) continue;
            pt = bezAt(path, u * u * (3 - 2 * u));
            var size = Math.round(lerp(g.compact ? 8 : 12, g.compact ? 5 : 8, u));
            ctx.fillStyle = i === SLOW && k % 2 === 0 ? CYAN : color;
            ctx.fillRect(pt[0] - size / 2, pt[1] - size / 2, size, size);
            if (i === SLOW && k % 2 === 0) {
              ctx.strokeStyle = TEAL; ctx.lineWidth = 1;
              ctx.strokeRect(pt[0] - size / 2 + 0.5, pt[1] - size / 2 + 0.5, size - 1, size - 1);
            }
          }
        } else if (active) {
          pt = bezAt(path, (t * (i === SLOW ? 0.45 : 0.9) + i * 0.37) % 1);
          ctx.fillStyle = color;
          ctx.fillRect(pt[0] - 2.5, pt[1] - 2.5, 5, 5);
        }

        /* Band inside the file; seams close once every lane has arrived. */
        b = bandBox(i, (g.gapX / 2) * (1 - stitch));
        var bh = b.h + (stitch === 1 && i < lanes.length - 1 && fade === 1 ? 0.5 : 0);
        ctx.fillStyle = color;
        ctx.fillRect(b.x, b.y, b.w * p, bh);
        if (i === SLOW && shared > SPLIT) {
          ctx.fillStyle = CYAN;
          ctx.fillRect(b.x + b.w * SPLIT, b.y, b.w * (shared - SPLIT), bh);
        }
      }

      /* Shared finish line across all lanes */
      if (lock > 0) {
        var fy = laneY(0) - half - 4, fh = laneY(lanes.length - 1) - laneY(0) + g.segH + 8;
        ctx.fillStyle = INK;
        ctx.fillRect(Math.round(g.x1), fy, 2, fh * lock);
      }

      var routeAlpha = 1 - span(t, T.end + 0.1, T.end + 0.5);
      if (motionQuery.matches) routeAlpha = 1;
      if (t >= T.steal && routeAlpha > 0) {
        ctx.globalAlpha = fade * routeAlpha;
        ctx.strokeStyle = TEAL;
        ctx.lineWidth = 1.5;
        ctx.setLineDash([4, 3]);
        var tip = partial(helpRoute(), ease(span(t, T.steal, T.help)));
        ctx.setLineDash([]);
        ctx.fillStyle = PAPER;
        ctx.fillRect(tip[0] - 5, tip[1] - 6, 10, 10);
        ctx.fillStyle = CYAN;
        ctx.fillRect(tip[0] - 3.5, tip[1] - 4.5, 7, 7);
        ctx.strokeRect(tip[0] - 3.5, tip[1] - 4.5, 7, 7);
      }

      var full = bandBox(0, 0), lastB = bandBox(lanes.length - 1, 0);
      var fullH = lastB.y + lastB.h - full.y;

      /* Seal: a hard-edged wipe fills the file, then the check is drawn. */
      ctx.globalAlpha = fade;
      if (seal > 0) {
        ctx.save();
        ctx.beginPath();
        ctx.rect(g.bx - 1, g.by, g.bw + 2, g.bh * seal);
        ctx.clip();
        blockPath();
        ctx.fillStyle = INK;
        ctx.fill();
        ctx.fillStyle = CYAN;
        ctx.fillRect(full.x, full.y, full.w, fullH);
        ctx.restore();
        if (seal < 1) {
          ctx.save();
          blockPath();
          ctx.clip();
          ctx.fillStyle = CYAN;
          ctx.fillRect(g.bx, g.by + g.bh * seal - 2, g.bw, 2);
          ctx.restore();
        }
      }
      if (check > 0) {
        var cx = full.x + full.w / 2, cy = full.y + fullH / 2, c = full.w * 0.24;
        ctx.strokeStyle = INK;
        ctx.lineWidth = g.small ? 3.5 : 6;
        ctx.lineCap = "square";
        ctx.lineJoin = "miter";
        partial([[cx - c, cy + c * 0.05], [cx - c * 0.3, cy + c * 0.72], [cx + c, cy - c * 0.62]], 1 - Math.pow(1 - check, 2));
        ctx.lineCap = "butt";
      }
      if (settle > 0) {
        ctx.globalAlpha = fade * settle;
        ctx.strokeStyle = TEAL;
        ctx.lineWidth = g.small ? 1.5 : 2;
        corners(settle);
      }
      ctx.globalAlpha = 1;

      ctx.strokeStyle = INK;
      ctx.lineWidth = 1.5;
      blockPath();
      ctx.stroke();
      ctx.lineWidth = 1;
      ctx.strokeStyle = seal > 0.2 && fade > 0.5 ? PAPER : INK;
      ctx.beginPath();
      ctx.moveTo(g.bx + g.bw - g.fold - 0.5, g.by);
      ctx.lineTo(g.bx + g.bw - g.fold - 0.5, g.by + g.fold + 0.5);
      ctx.lineTo(g.bx + g.bw, g.by + g.fold + 0.5);
      ctx.stroke();

      syncPhases(phaseAt(t));
    }

    function syncPhases(n) {
      var key = motionQuery.matches ? 9 : n;
      if (key === shown) return;
      shown = key;
      phases.forEach(function (li, i) {
        li.classList.toggle("is-active", motionQuery.matches ? i === 3 : i === n);
        li.classList.toggle("is-past", motionQuery.matches ? i < 3 : i < n);
      });
    }

    function tick(now) {
      raf = 0;
      if (last) time = (time + Math.min((now - last) / 1000, 0.05)) % T.total;
      last = now;
      draw(time);
      raf = requestAnimationFrame(tick);
    }

    function sync() {
      var reduced = motionQuery.matches;
      var run = !reduced && !userPaused && visible && !document.hidden;
      if (run && !raf) { last = 0; raf = requestAnimationFrame(tick); }
      if (!run && raf) { cancelAnimationFrame(raf); raf = 0; }
      toggle.hidden = reduced;
      toggle.firstChild.nodeValue = userPaused ? "Play" : "Pause";
      root.setAttribute("data-state", reduced ? "static" : run ? "running" : "paused");
    }

    toggle.addEventListener("click", function () { userPaused = !userPaused; sync(); });
    document.addEventListener("visibilitychange", sync);
    onChange(motionQuery, function () {
      time = motionQuery.matches ? T.merged : 0;
      shown = -1;
      draw(time);
      sync();
    });
    if ("IntersectionObserver" in window) {
      new IntersectionObserver(function (entries) {
        visible = entries[entries.length - 1].isIntersecting;
        sync();
      }).observe(canvas);
    }
    var redraw = function () { layout(); draw(time); };
    if ("ResizeObserver" in window) new ResizeObserver(redraw).observe(canvas);
    else window.addEventListener("resize", redraw);

    time = motionQuery.matches ? T.merged : 0;
    redraw();
    sync();
  }

  /* ------------------------------------------------------------------ */
  /* How it works: stage diagrams (560 x 400)                            */
  /* ------------------------------------------------------------------ */

  function R(x, y, w, h, c, extra) { return '<rect x="' + x + '" y="' + y + '" width="' + w + '" height="' + h + '" class="' + c + '"' + (extra || "") + "/>"; }
  function L(d, c, extra) { return '<path d="' + d + '" class="' + (c || "d-line") + '"' + (extra || "") + "/>"; }
  function X(x, y, s, c, anchor) { return '<text x="' + x + '" y="' + y + '" class="' + (c || "d-label") + '"' + (anchor ? ' text-anchor="' + anchor + '"' : "") + ">" + s + "</text>"; }
  function I(i) { return ' style="--i:' + i + '"'; }
  function G(i, body) { return '<g class="d-rise"' + I(i) + ">" + body + "</g>"; }
  var NAMES = ["A", "B", "C", "D"];

  function lane(y, p, name, cls, i, w) {
    var x = 36;
    w = w || 524;
    return X(0, y + 11, name) + R(x, y - 8, w, 24, "d-track") +
      R(x, y - 8, w * p, 24, (cls || "d-fill") + " d-grow", I(i)) +
      L("M" + x + " " + (y + 4) + "h" + w, "d-seg");
  }

  var diagrams = [
    /* Split ranges */
    function () {
      var out = X(0, 36, "File start") + X(560, 36, "Content-Length", "d-label", "end") +
        L("M0.5 52v16M559.5 52v16M0 60h560") + R(0.5, 82.5, 559, 40, "d-outline");
      for (var i = 0; i < 4; i++) {
        var x = i * 140, y = 164 + i * 58;
        out += R(x + 6, 89, 128, 27, "d-track");
        if (i) out += L("M" + x + " 74v56", "d-cyan-line");
        out += G(i, L("M" + (x + 70) + " 124V" + y, "d-faint") +
          R(x + 5, y, 130, 44, "d-fill") + R(x + 5, y, 6, 44, "d-cyan") +
          '<text x="' + (x + 73) + '" y="' + (y + 29) + '" text-anchor="middle" font-size="19" font-weight="600" fill="#080b14">Range ' + NAMES[i] + "</text>");
      }
      return out;
    },
    /* Parallel streams */
    function () {
      var ps = [0.78, 0.56, 0.68, 0.4];
      var out = X(0, 26, "HTTP range requests"), i;
      for (i = 0; i < 4; i++) {
        var y = 72 + i * 56;
        out += L("M36 " + (y - 18) + "h" + 524 * ps[i], "d-cyan-line d-flow") +
          lane(y, ps[i], NAMES[i], "d-fill", i) + R(36 + 524 * ps[i], y - 20, 2.5, 40, "d-cyan");
      }
      var map = X(0, 312, "Pre-allocated file") + R(0.5, 330.5, 559, 46, "d-outline");
      for (i = 0; i < 4; i++) {
        map += R(i * 140 + 6, 337, 128 * ps[i], 33, "d-fill");
        if (i) map += L("M" + i * 140 + " 331v45", "d-cyan-line");
      }
      return out + G(3, map);
    },
    /* Work stealing */
    function () {
      var w = 496, x0 = 36, end = x0 + w;
      var from = x0 + w * 0.3, split = x0 + w * 0.65;
      return lane(36, 1, "A", "d-cyan", 0, w) +
        X(36, 86, "Finished early", "d-accent") +
        lane(130, 0.78, "B", "d-fill", 0, w) +
        lane(196, 0.7, "C", "d-fill", 0, w) +
        lane(296, 0.3, "D", "d-fill", 0, w) +
        X(36, 270, "Slowest") +
        G(3, R(split, 288, end - split, 24, "d-dash") + R(split, 288, (end - split) * 0.45, 24, "d-cyan") +
          L("M" + (end + 8) + " 40H558V246H" + split + "V280", "d-cyan-line") +
          L("M" + (split - 7) + " 272l7 8 7-8", "d-cyan-line") +
          X(split - 16, 270, "A moves here", "d-accent", "end") +
          L("M" + from + " 326v10H" + (split - 3) + "v-10") +
          L("M" + (split + 3) + " 326v10H" + end + "v-10", "d-cyan-line") +
          X((from + split) / 2, 366, "D keeps", "d-label", "middle") +
          X((split + end) / 2, 366, "A takes tail", "d-accent", "middle"));
    },
    /* Checkpoint */
    function () {
      var out = X(0, 50, "Kept", "d-strong") + X(560, 50, "Dropped on restart", "d-label", "end") +
        R(330, 74, 230, 36, "d-track") + R(0, 74, 330, 36, "d-fill d-grow") +
        L("M0 92h330", "d-seg") +
        G(2, R(338.5, 80.5, 110, 23, "d-dash")) +
        R(329, 64, 3, 56, "d-cyan") + L("M330 120V150H75V176", "d-cyan-line");
      ["temp", "sync", "rename"].forEach(function (label, i) {
        var x = i * 205;
        out += G(i + 1, R(x + 0.5, 186.5, 149, 54, "d-outline") + X(x + 75, 220, label, "d-strong", "middle") +
          (i < 2 ? L("M" + (x + 158) + " 214h38m-8-6 8 6-8 6", "d-cyan-line") : ""));
      });
      return out + G(4, L("M485 242v42H150v26") +
        R(0, 312, 300, 58, "d-cyan") + '<text x="150" y="348" text-anchor="middle" font-size="21" font-weight="600" fill="#080b14">.jxstate</text>' +
        R(330.5, 312.5, 229, 57, "d-dash") + X(445, 348, ".jxstate.bak", "d-label", "middle"));
    },
    /* Stitch and verify */
    function () {
      var out = X(0, 54, "One continuous file", "d-strong") + R(0, 78, 560, 60, "d-cyan d-grow") +
        L("M0.5 154v12M559.5 154v12M0 160h560", "d-cyan-line"), i;
      for (i = 1; i < 4; i++) out += '<path d="M' + i * 140 + ' 78v60" stroke="#080b14" opacity="0.3"/>';
      [["Contiguous coverage", "Verified"], ["MD5 / SHA-256", "Optional"], ["Temporary .jxstate", "Removed"]].forEach(function (r, n) {
        var y = 232 + n * 62;
        out += G(n + 1, L("M4 " + (y - 6) + "l7 7 13-14", "d-cyan-line") +
          X(44, y + 2, r[0], "d-strong") + X(560, y + 2, r[1], "d-accent", "end") +
          L("M0 " + (y + 26) + "h560", "d-faint"));
      });
      return out;
    }
  ];

  function initStory() {
    var story = $("[data-story]");
    if (!story) return;
    var steps = $$("[data-step]", story);
    var stack = $("[data-stack]", story);
    var bars = $$("[data-progress] span", story);

    $$("[data-diagram]", story).forEach(function (svg) {
      svg.innerHTML = diagrams[Number(svg.getAttribute("data-diagram"))]();
    });
    var clones = $$("[data-figure]", story).map(function (fig) {
      var c = fig.cloneNode(true);
      c.removeAttribute("data-figure");
      stack.appendChild(c);
      return c;
    });
    story.classList.add("is-enhanced");

    var current = -1, queued = false;
    function update() {
      queued = false;
      var line = window.innerHeight * 0.42, idx = 0;
      steps.forEach(function (s, i) { if (s.getBoundingClientRect().top < line) idx = i; });
      if (idx === current) return;
      current = idx;
      steps.forEach(function (s, i) {
        s.classList.toggle("is-active", i === idx);
        if (i === idx) s.setAttribute("aria-current", "step"); else s.removeAttribute("aria-current");
        clones[i].classList.toggle("is-active", i === idx);
        bars[i].classList.toggle("is-done", i <= idx);
      });
    }
    function queue() { if (!queued) { queued = true; requestAnimationFrame(update); } }
    window.addEventListener("scroll", queue, { passive: true });
    window.addEventListener("resize", queue);
    update();

    if ("IntersectionObserver" in window) {
      new IntersectionObserver(function (entries) {
        stack.classList.toggle("is-visible", entries[entries.length - 1].isIntersecting);
      }).observe(stack);
    } else stack.classList.add("is-visible");
  }

  /* ------------------------------------------------------------------ */
  /* Showcase                                                            */
  /* ------------------------------------------------------------------ */

  function initShowcase() {
    var group = $("[data-theme-switch]");
    var img = $("[data-desktop-shot]");
    var caption = $("[data-desktop-caption]");
    if (group && img) {
      group.hidden = false;
      var buttons = $$("button", group);
      buttons.forEach(function (btn) {
        btn.addEventListener("click", function () {
          var theme = btn.getAttribute("data-shot");
          img.src = "assets/" + theme + "-main.png";
          img.alt = "Fetchlumo Windows desktop main queue in " + theme + " theme, with example download rows";
          caption.textContent = "Windows desktop main queue, " + theme + " theme";
          buttons.forEach(function (b) { b.setAttribute("aria-pressed", String(b === btn)); });
        });
      });
    }

    /* Make the phone strip keyboard-scrollable only while it overflows. */
    var phones = $("[data-phones]");
    if (phones && "ResizeObserver" in window) {
      new ResizeObserver(function () {
        if (phones.scrollWidth > phones.clientWidth + 1) {
          phones.setAttribute("tabindex", "0");
          phones.setAttribute("role", "region");
          phones.setAttribute("aria-label", "Android screenshots");
        } else {
          ["tabindex", "role", "aria-label"].forEach(function (a) { phones.removeAttribute(a); });
        }
      }).observe(phones);
    }
  }

  initStreams();
  initStory();
  initShowcase();
})();

(function () {
  var canvas = document.getElementById("engine-sim-canvas");
  if (!canvas) return;
  var ctx = canvas.getContext("2d");
  if (!ctx) return;

  var btnToggle = document.getElementById("sim-toggle");
  var btnRestart = document.getElementById("sim-restart");
  var btnReset = document.getElementById("sim-reset");
  var slider = document.getElementById("sim-streams");

  var outStreams = document.getElementById("sim-out-streams");
  var outRanges = document.getElementById("sim-out-ranges");
  var outGen = document.getElementById("sim-out-gen");
  var outState = document.getElementById("sim-out-state");
  var outMult = document.getElementById("sim-speedup-mult");
  var outCoreLabel = document.getElementById("sim-core-label");
  var outBaseSpeed = document.getElementById("sim-speed-base");
  var outCoreSpeed = document.getElementById("sim-speed-core");
  var barBase = document.getElementById("sim-bar-base");
  var barCore = document.getElementById("sim-bar-core");

  var FILE_MIB = 128;
  var reducedMotion = window.matchMedia && window.matchMedia("(prefers-reduced-motion: reduce)").matches;

  var streamCount = slider ? parseInt(slider.value, 10) || 6 : 6;
  var running = !reducedMotion;
  var userPaused = false;
  var inViewport = true;
  var tabVisible = !document.hidden;

  var lanes = [];
  var generation = 1;
  var bakGeneration = 0;
  var checkpointTimer = 0;
  var checkpointPulse = 0;
  var restartFlash = 0;
  var stealFlash = null;
  var stealCooldown = 0;
  var stateLabel = "Downloading";
  var stitchProgress = 0;
  var simElapsed = 0;
  var completed = false;
  var lastTime = 0;
  var rafId = 0;
  var reducedStage = 0;

  function themeColors() {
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
        accentSoft: "rgba(0, 123, 131, 0.18)",
        durable: "#047857",
        inflight: "#007b83",
        stolen: "#b45309",
        danger: "#b91c1c"
      };
    }
    return {
      bg: "#090d16",
      panel: "#111827",
      border: "rgba(255, 255, 255, 0.12)",
      track: "#1a2234",
      text: "#f4f5f7",
      muted: "#9ba3b4",
      accent: "#00e6f0",
      accentSoft: "rgba(0, 230, 240, 0.18)",
      durable: "#10b981",
      inflight: "#00e6f0",
      stolen: "#f59e0b",
      danger: "#ef4444"
    };
  }

  function createLanes(count) {
    lanes = [];
    var chunk = FILE_MIB / count;
    for (var i = 0; i < count; i++) {
      var start = i * chunk;
      var end = i === count - 1 ? FILE_MIB : (i + 1) * chunk;
      var speed = 5.5 + ((i * 37) % 7) * 1.15;
      if (i === count - 1 && count > 2) speed = 3.2;
      lanes.push({
        id: i + 1,
        start: start,
        end: end,
        cursor: start,
        durable: start,
        segments: [{
          start: start,
          end: end,
          cursor: start,
          durable: start
        }],
        speed: speed,
        packetPhase: (i * 0.27) % 1,
        stolenFrom: 0,
        active: true
      });
    }
  }

  function resetSimulation(keepPaused) {
    createLanes(streamCount);
    generation = 1;
    bakGeneration = 0;
    checkpointTimer = 0;
    checkpointPulse = 0;
    restartFlash = 0;
    stealFlash = null;
    stealCooldown = 0;
    stitchProgress = 0;
    simElapsed = 0;
    completed = false;
    stateLabel = keepPaused ? "Paused" : "Downloading";
    if (!keepPaused && !reducedMotion) {
      running = true;
      userPaused = false;
    }
    syncUI();
    draw();
  }

  function totalDownloaded() {
    var sum = 0;
    for (var i = 0; i < lanes.length; i++) {
      var segs = lanes[i].segments;
      for (var s = 0; s < segs.length; s++) {
        sum += Math.max(0, segs[s].cursor - segs[s].start);
      }
    }
    return Math.min(FILE_MIB, sum);
  }

  function activeLaneCount() {
    var n = 0;
    for (var i = 0; i < lanes.length; i++) {
      var segs = lanes[i].segments;
      for (var s = 0; s < segs.length; s++) {
        if (segs[s].cursor < segs[s].end - 0.01) {
          n++;
          break;
        }
      }
    }
    return n;
  }

  function allComplete() {
    for (var i = 0; i < lanes.length; i++) {
      var segs = lanes[i].segments;
      for (var s = 0; s < segs.length; s++) {
        if (segs[s].cursor < segs[s].end - 0.01) return false;
      }
    }
    return true;
  }

  function performCheckpoint() {
    for (var i = 0; i < lanes.length; i++) {
      var segs = lanes[i].segments;
      for (var s = 0; s < segs.length; s++) {
        segs[s].durable = segs[s].cursor;
      }
      lanes[i].durable = lanes[i].cursor;
    }
    bakGeneration = generation;
    generation += 1;
    checkpointPulse = 1;
    stateLabel = "Checkpoint sync";
  }

  function triggerRestart() {
    if (completed) {
      resetSimulation(false);
      for (var k = 0; k < lanes.length; k++) {
        var seg = lanes[k].segments[0];
        var span = seg.end - seg.start;
        seg.durable = seg.start + span * 0.42;
        seg.cursor = seg.start + span * 0.68;
        lanes[k].durable = seg.durable;
        lanes[k].cursor = seg.cursor;
      }
      generation = 2;
      bakGeneration = 1;
    }
    restartFlash = 1;
    for (var i = 0; i < lanes.length; i++) {
      var segs = lanes[i].segments;
      for (var s = 0; s < segs.length; s++) {
        segs[s].cursor = segs[s].durable;
      }
      lanes[i].cursor = lanes[i].durable;
    }
    stateLabel = "Restart recovery";
    if (!userPaused && !reducedMotion) {
      running = true;
    }
    syncUI();
    draw();
  }

  function tryWorkSteal() {
    if (stealCooldown > 0 || lanes.length < 2) return;
    var idle = null;
    var slowest = null;
    var slowestSeg = null;
    var maxRemaining = 0;

    for (var i = 0; i < lanes.length; i++) {
      var laneSegs = lanes[i].segments;
      var activeSeg = null;
      for (var s = 0; s < laneSegs.length; s++) {
        if (laneSegs[s].cursor < laneSegs[s].end - 0.01) {
          activeSeg = laneSegs[s];
          break;
        }
      }
      if (!activeSeg && !idle) {
        idle = lanes[i];
      }
      if (activeSeg) {
        var rem = activeSeg.end - activeSeg.cursor;
        if (rem > maxRemaining && rem > 4) {
          maxRemaining = rem;
          slowest = lanes[i];
          slowestSeg = activeSeg;
        }
      }
    }

    if (idle && slowest && slowestSeg && idle !== slowest) {
      var splitPoint = slowestSeg.cursor + (slowestSeg.end - slowestSeg.cursor) * 0.5;
      var oldEnd = slowestSeg.end;
      slowestSeg.end = splitPoint;
      slowest.end = splitPoint;
      var newSeg = {
        start: splitPoint,
        end: oldEnd,
        cursor: splitPoint,
        durable: splitPoint
      };
      idle.segments.push(newSeg);
      idle.start = splitPoint;
      idle.end = oldEnd;
      idle.cursor = splitPoint;
      idle.durable = splitPoint;
      idle.stolenFrom = slowest.id;
      stealFlash = {
        fromId: idle.id,
        targetId: slowest.id,
        timer: 1
      };
      stealCooldown = 1.2;
      stateLabel = "Work-stealing";
    }
  }

  function step(dt) {
    if (completed) {
      if (stitchProgress < 1) {
        stitchProgress = Math.min(1, stitchProgress + dt * 1.4);
      }
      return;
    }

    simElapsed += dt;

    if (restartFlash > 0) {
      restartFlash = Math.max(0, restartFlash - dt * 1.8);
    }
    if (checkpointPulse > 0) {
      checkpointPulse = Math.max(0, checkpointPulse - dt * 1.2);
    }
    if (stealCooldown > 0) {
      stealCooldown = Math.max(0, stealCooldown - dt);
    }
    if (stealFlash) {
      stealFlash.timer -= dt * 1.1;
      if (stealFlash.timer <= 0) stealFlash = null;
    }

    for (var i = 0; i < lanes.length; i++) {
      var lane = lanes[i];
      var segs = lane.segments;
      for (var s = 0; s < segs.length; s++) {
        if (segs[s].cursor < segs[s].end) {
          segs[s].cursor = Math.min(segs[s].end, segs[s].cursor + lane.speed * dt);
          lane.start = segs[s].start;
          lane.end = segs[s].end;
          lane.cursor = segs[s].cursor;
          lane.durable = segs[s].durable;
          lane.packetPhase = (lane.packetPhase + dt * (0.9 + lane.speed * 0.08)) % 1;
          break;
        }
      }
    }

    tryWorkSteal();

    checkpointTimer += dt;
    if (checkpointTimer >= 1.8) {
      checkpointTimer = 0;
      performCheckpoint();
    } else if (restartFlash <= 0 && !stealFlash && checkpointPulse <= 0) {
      stateLabel = "Downloading";
    }

    if (allComplete()) {
      for (var j = 0; j < lanes.length; j++) {
        var jSegs = lanes[j].segments;
        for (var js = 0; js < jSegs.length; js++) {
          jSegs[js].cursor = jSegs[js].end;
          jSegs[js].durable = jSegs[js].end;
        }
        lanes[j].cursor = lanes[j].end;
        lanes[j].durable = lanes[j].end;
      }
      completed = true;
      stitchProgress = 0.05;
      stateLabel = "Verified";
      running = false;
    }
  }

  function syncUI() {
    if (btnToggle) {
      if (reducedMotion) {
        btnToggle.textContent = "Step stage";
      } else if (completed) {
        btnToggle.textContent = "Replay";
      } else {
        btnToggle.textContent = running ? "Pause" : "Resume";
      }
    }
    if (outStreams) {
      outStreams.textContent = activeLaneCount() + " / " + lanes.length;
    }
    if (outRanges) {
      var mib = Math.round(totalDownloaded());
      outRanges.textContent = mib + " / " + FILE_MIB + " MiB";
    }
    if (outGen) {
      outGen.textContent = ".jxstate #" + generation;
    }
    if (outState) {
      outState.textContent = stateLabel;
    }

    var baseSpeed = 5.5;
    var n = lanes.length || 1;
    var rawSum = 0;
    for (var i = 0; i < n; i++) {
      rawSum += lanes[i].speed;
    }
    var efficiency = 1 / (1 + 0.16 * (n - 1));
    var coreSpeed = n === 1 ? baseSpeed : rawSum * efficiency;
    var mult = coreSpeed / baseSpeed;
    var maxScale = 40;

    if (outCoreLabel) {
      outCoreLabel.textContent = n === 1
        ? "1 parallel stream (Fetchlumo Rust core)"
        : n + " parallel streams (Fetchlumo Rust core)";
    }
    if (outBaseSpeed) {
      outBaseSpeed.textContent = "1.0x";
    }
    if (outCoreSpeed) {
      outCoreSpeed.textContent = mult.toFixed(1) + "x";
    }
    if (outMult) {
      outMult.textContent = mult.toFixed(1) + "x vs 1 stream";
    }
    if (barBase) {
      barBase.style.width = Math.min(100, Math.round((baseSpeed / maxScale) * 100)) + "%";
    }
    if (barCore) {
      barCore.style.width = Math.min(100, Math.round((coreSpeed / maxScale) * 100)) + "%";
    }
  }

  function resizeCanvas() {
    var rect = canvas.parentElement.getBoundingClientRect();
    var dpr = Math.min(window.devicePixelRatio || 1, 2);
    var w = Math.max(300, Math.floor(rect.width));
    var h = w < 460 ? 290 : 320;
    if (canvas.width !== Math.floor(w * dpr) || canvas.height !== Math.floor(h * dpr)) {
      canvas.width = Math.floor(w * dpr);
      canvas.height = Math.floor(h * dpr);
      canvas.style.width = w + "px";
      canvas.style.height = h + "px";
    }
    return { w: w, h: h, dpr: dpr };
  }

  function draw() {
    var size = resizeCanvas();
    var w = size.w;
    var h = size.h;
    var dpr = size.dpr;
    var c = themeColors();
    var compact = w < 420;

    ctx.save();
    ctx.scale(dpr, dpr);
    ctx.clearRect(0, 0, w, h);

    ctx.fillStyle = c.bg;
    ctx.fillRect(0, 0, w, h);

    var pad = compact ? 10 : 14;
    var sourceW = compact ? 0 : 68;
    var gutterW = compact ? 24 : 54;
    var mapH = 44;
    var ckptH = 34;
    var lanesTop = pad + 16;
    var lanesBottom = h - mapH - ckptH - pad - 18;
    var lanesH = Math.max(90, lanesBottom - lanesTop);
    var gutterLeft = compact ? pad : pad + sourceW + 6;
    var trackLeft = gutterLeft + gutterW + 6;
    var trackRight = w - pad;
    var trackW = Math.max(90, trackRight - trackLeft);

    if (!compact) {
      ctx.strokeStyle = c.border;
      ctx.lineWidth = 1;
      ctx.strokeRect(pad, lanesTop, sourceW, lanesH);
      ctx.fillStyle = c.panel;
      ctx.fillRect(pad + 1, lanesTop + 1, sourceW - 2, lanesH - 2);

      ctx.fillStyle = c.accent;
      ctx.font = "600 10px monospace";
      ctx.textAlign = "center";
      ctx.fillText("ORIGIN", pad + sourceW / 2, lanesTop + lanesH / 2 - 5);
      ctx.fillStyle = c.muted;
      ctx.font = "10px monospace";
      ctx.fillText("HTTPS", pad + sourceW / 2, lanesTop + lanesH / 2 + 9);
    }

    var n = lanes.length;
    var rowGap = n > 10 ? 3 : 5;
    var rowH = Math.max(8, Math.floor((lanesH - rowGap * (n - 1)) / n));
    var lanePalette = ["#00b4d8", "#10b981", "#38bdf8", "#a78bfa", "#f59e0b", "#ec4899", "#22d3ee", "#34d399", "#60a5fa", "#c084fc", "#fbbf24", "#f472b6"];

    for (var i = 0; i < n; i++) {
      var lane = lanes[i];
      var y = lanesTop + i * (rowH + rowGap);
      var midY = y + rowH / 2;
      var span = Math.max(0.01, lane.end - lane.start);
      var pct = Math.max(0, Math.min(1, (lane.cursor - lane.start) / span));
      var laneColor = lanePalette[i % lanePalette.length];

      if (!compact) {
        ctx.strokeStyle = c.border;
        ctx.lineWidth = 1;
        ctx.beginPath();
        ctx.moveTo(pad + sourceW, midY);
        ctx.lineTo(trackLeft, midY);
        ctx.stroke();

        if (pct < 1 && running && !reducedMotion) {
          var streamPhase = (lane.packetPhase * 2) % 1;
          var pktX = pad + sourceW + streamPhase * (trackLeft - (pad + sourceW) - 4);
          ctx.fillStyle = lane.stolenFrom ? c.stolen : laneColor;
          ctx.fillRect(pktX, midY - 1.5, 5, 3);
        }
      }

      ctx.fillStyle = c.muted;
      ctx.font = compact ? "9px monospace" : "10px monospace";
      ctx.textAlign = "right";
      var gutterLabel = compact ? "S" + lane.id : "S" + lane.id + " " + Math.round(lane.start) + "-" + Math.round(lane.end) + "M";
      ctx.fillText(gutterLabel, gutterLeft + gutterW, midY + 3.5);

      ctx.fillStyle = c.track;
      ctx.fillRect(trackLeft, y, trackW, rowH);

      var fillColor = restartFlash > 0.2 ? c.danger : (lane.stolenFrom ? c.stolen : laneColor);
      ctx.fillStyle = fillColor;
      ctx.fillRect(trackLeft, y, trackW * pct, rowH);

      if (pct > 0.04 && pct < 1 && running && !reducedMotion) {
        for (var p = 0; p < 2; p++) {
          var pOff = ((lane.packetPhase + p * 0.5) % 1) * (trackW * pct);
          ctx.fillStyle = "#ffffff";
          ctx.globalAlpha = 0.65;
          ctx.fillRect(Math.min(trackLeft + trackW * pct - 6, trackLeft + pOff), y + 1, 5, Math.max(2, rowH - 2));
        }
        ctx.globalAlpha = 1;
      }

      if (!compact && lane.stolenFrom && rowH >= 12) {
        ctx.fillStyle = "#ffffff";
        ctx.font = "9px monospace";
        ctx.textAlign = "left";
        ctx.fillText("steal S" + lane.stolenFrom, trackLeft + 5, midY + 3);
      }
    }

    if (stealFlash && stealFlash.timer > 0) {
      ctx.save();
      ctx.strokeStyle = c.stolen;
      ctx.lineWidth = 2;
      ctx.setLineDash([4, 3]);
      var yFrom = lanesTop + (stealFlash.fromId - 1) * (rowH + rowGap) + rowH / 2;
      var yTo = lanesTop + (stealFlash.targetId - 1) * (rowH + rowGap) + rowH / 2;
      ctx.beginPath();
      ctx.moveTo(trackLeft + trackW * 0.25, yFrom);
      ctx.lineTo(trackLeft - 6, (yFrom + yTo) / 2);
      ctx.lineTo(trackLeft + 6, yTo);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = c.stolen;
      ctx.beginPath();
      ctx.arc(trackLeft + 6, yTo, 3, 0, Math.PI * 2);
      ctx.fill();
      ctx.restore();
    }

    var mapY = lanesBottom + 10;
    ctx.fillStyle = c.muted;
    ctx.font = compact ? "9px monospace" : "10px monospace";
    ctx.textAlign = "left";
    ctx.fillText("FILE BYTE MAP (0 - " + FILE_MIB + " MiB)", pad, mapY - 3);

    var mapW = w - pad * 2;
    ctx.fillStyle = c.track;
    ctx.fillRect(pad, mapY, mapW, 20);
    ctx.strokeStyle = c.border;
    ctx.strokeRect(pad, mapY, mapW, 20);

    if (lanes.length > 1 && simElapsed > 0.1 && !completed) {
      var ghostMiB = Math.min(FILE_MIB, simElapsed * 5.5);
      var ghostX = pad + (ghostMiB / FILE_MIB) * mapW;
      ctx.save();
      ctx.strokeStyle = c.muted;
      ctx.globalAlpha = 0.65;
      ctx.setLineDash([3, 2]);
      ctx.beginPath();
      ctx.moveTo(ghostX, mapY - 2);
      ctx.lineTo(ghostX, mapY + 22);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.fillStyle = c.muted;
      ctx.font = "9px monospace";
      ctx.textAlign = ghostX > pad + mapW - 56 ? "right" : "left";
      ctx.fillText("1-stream", ghostX + (ghostX > pad + mapW - 56 ? -4 : 4), mapY + 13);
      ctx.restore();
    }

    for (var m = 0; m < lanes.length; m++) {
      var l = lanes[m];
      var lColor = lanePalette[m % lanePalette.length];
      var mSegs = l.segments;
      for (var ms = 0; ms < mSegs.length; ms++) {
        var seg = mSegs[ms];
        var x0 = pad + (seg.start / FILE_MIB) * mapW;
        var xDur = pad + (seg.durable / FILE_MIB) * mapW;
        var xCur = pad + (seg.cursor / FILE_MIB) * mapW;

        if (xDur > x0) {
          ctx.fillStyle = lColor;
          ctx.globalAlpha = 0.85;
          ctx.fillRect(x0, mapY + 1, xDur - x0, 18);
          ctx.globalAlpha = 1;
        }
        if (xCur > xDur) {
          ctx.fillStyle = restartFlash > 0.2 ? c.danger : c.inflight;
          ctx.globalAlpha = 0.45;
          ctx.fillRect(xDur, mapY + 1, xCur - xDur, 18);
          ctx.globalAlpha = 1;
        }
        if (!completed && x0 > pad + 1) {
          ctx.fillStyle = c.bg;
          ctx.fillRect(x0 - 1, mapY, 2, 20);
        }
      }
    }

    if (completed && stitchProgress > 0) {
      ctx.fillStyle = c.durable;
      ctx.globalAlpha = Math.min(1, stitchProgress);
      ctx.fillRect(pad, mapY + 1, mapW * stitchProgress, 18);
      ctx.globalAlpha = 1;
      ctx.fillStyle = "#ffffff";
      ctx.font = "600 10px monospace";
      ctx.textAlign = "center";
      ctx.fillText("COVERAGE VERIFIED // STITCHED", pad + mapW / 2, mapY + 13);
    }

    var ckptY = mapY + 28;
    var boxW = Math.min(compact ? 140 : 195, (mapW - 10) * 0.56);
    if (checkpointPulse > 0.15) {
      ctx.save();
      ctx.strokeStyle = c.accent;
      ctx.globalAlpha = checkpointPulse;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.moveTo(pad + boxW / 2, mapY + 20);
      ctx.lineTo(pad + boxW / 2, ckptY);
      ctx.stroke();
      ctx.restore();
    }

    ctx.fillStyle = c.panel;
    ctx.strokeStyle = checkpointPulse > 0.2 ? c.accent : c.border;
    ctx.lineWidth = checkpointPulse > 0.2 ? 2 : 1;
    ctx.fillRect(pad, ckptY, boxW, 24);
    ctx.strokeRect(pad, ckptY, boxW, 24);

    ctx.fillStyle = c.text;
    ctx.font = compact ? "9px monospace" : "10px monospace";
    ctx.textAlign = "left";
    ctx.fillText(compact ? ".jxstate #" + generation : ".jxstate #" + generation + " (tmp->sync->rename)", pad + 8, ckptY + 15);

    var bakX = pad + boxW + 8;
    var bakW = Math.min(compact ? 110 : 140, mapW - boxW - 8);
    ctx.fillStyle = c.panel;
    ctx.strokeStyle = c.border;
    ctx.lineWidth = 1;
    ctx.fillRect(bakX, ckptY, bakW, 24);
    ctx.strokeRect(bakX, ckptY, bakW, 24);
    ctx.fillStyle = c.muted;
    ctx.fillText(".jxstate.bak #" + bakGeneration, bakX + 8, ckptY + 15);

    ctx.restore();
  }

  function loop(ts) {
    if (!lastTime) lastTime = ts;
    var dt = Math.min(0.05, (ts - lastTime) / 1000);
    lastTime = ts;

    if (running && inViewport && tabVisible && !reducedMotion) {
      step(dt);
      syncUI();
      draw();
    }
    rafId = window.requestAnimationFrame(loop);
  }

  if (btnToggle) {
    btnToggle.addEventListener("click", function () {
      if (reducedMotion) {
        reducedStage = (reducedStage + 1) % 5;
        if (reducedStage === 0) resetSimulation(true);
        if (reducedStage === 1) {
          for (var i = 0; i < lanes.length; i++) {
            var rSeg = lanes[i].segments[0];
            var rSpan = rSeg.end - rSeg.start;
            rSeg.cursor = rSeg.start + rSpan * 0.55;
            rSeg.durable = rSeg.start + rSpan * 0.35;
            lanes[i].cursor = rSeg.cursor;
            lanes[i].durable = rSeg.durable;
          }
          stateLabel = "Downloading";
        }
        if (reducedStage === 2) {
          performCheckpoint();
        }
        if (reducedStage === 3) {
          triggerRestart();
        }
        if (reducedStage === 4) {
          for (var j = 0; j < lanes.length; j++) {
            var rSegs = lanes[j].segments;
            for (var rs = 0; rs < rSegs.length; rs++) {
              rSegs[rs].cursor = rSegs[rs].end;
              rSegs[rs].durable = rSegs[rs].end;
            }
            lanes[j].cursor = lanes[j].end;
            lanes[j].durable = lanes[j].end;
          }
          completed = true;
          stitchProgress = 1;
          stateLabel = "Verified";
        }
        syncUI();
        draw();
        return;
      }

      if (completed) {
        resetSimulation(false);
        return;
      }

      running = !running;
      userPaused = !running;
      stateLabel = running ? "Downloading" : "Paused";
      syncUI();
    });
  }

  if (btnRestart) {
    btnRestart.addEventListener("click", function () {
      triggerRestart();
    });
  }

  if (btnReset) {
    btnReset.addEventListener("click", function () {
      resetSimulation(false);
    });
  }

  if (slider) {
    slider.addEventListener("input", function () {
      streamCount = parseInt(slider.value, 10) || 6;
      resetSimulation(userPaused);
    });
  }

  document.addEventListener("visibilitychange", function () {
    tabVisible = !document.hidden;
    lastTime = 0;
  });

  if ("IntersectionObserver" in window) {
    var io = new IntersectionObserver(function (entries) {
      inViewport = entries[0] && entries[0].isIntersecting;
      lastTime = 0;
    }, { threshold: 0.1 });
    io.observe(canvas);
  }

  window.addEventListener("resize", draw);

  window.FetchlumoSim = {
    setStage: function (stageIndex) {
      if (stageIndex === 0) resetSimulation(false);
      if (stageIndex === 1) {
        resetSimulation(false);
        for (var i = 0; i < lanes.length; i++) {
          var sSeg = lanes[i].segments[0];
          sSeg.cursor = sSeg.start + (sSeg.end - sSeg.start) * 0.45;
          lanes[i].cursor = sSeg.cursor;
        }
      }
      if (stageIndex === 2) {
        resetSimulation(false);
        lanes[0].segments[0].cursor = lanes[0].segments[0].end;
        lanes[0].cursor = lanes[0].end;
        tryWorkSteal();
      }
      if (stageIndex === 3) {
        triggerRestart();
      }
      if (stageIndex === 4) {
        for (var j = 0; j < lanes.length; j++) {
          var fSegs = lanes[j].segments;
          for (var fs = 0; fs < fSegs.length; fs++) {
            fSegs[fs].cursor = fSegs[fs].end;
            fSegs[fs].durable = fSegs[fs].end;
          }
          lanes[j].cursor = lanes[j].end;
          lanes[j].durable = lanes[j].end;
        }
        completed = true;
        stitchProgress = 1;
        stateLabel = "Verified";
      }
      syncUI();
      draw();
    }
  };

  resetSimulation(reducedMotion);
  if (!reducedMotion) {
    rafId = window.requestAnimationFrame(loop);
  }
})();

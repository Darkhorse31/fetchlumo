(() => {
  const chapters = Array.from(document.querySelectorAll('.chapter'));
  const nav = document.querySelector('.chapter-nav');
  const links = Array.from(nav.querySelectorAll('a'));
  const prev = document.querySelector('.deck-prev');
  const next = document.querySelector('.deck-next');
  const stepIndicator = document.getElementById('step-indicator');
  const stream = document.querySelector('.stream');
  const comparison = document.querySelector('.comparison');
  const motionToggle = comparison.querySelector('.motion-toggle');
  const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
  const contentsDialog = document.getElementById('contents-dialog');
  const contentsList = document.getElementById('contents-list');
  const contentsClose = document.getElementById('contents-close');
  const contentsTriggers = [
    document.getElementById('contents-btn-desktop'),
    document.getElementById('contents-btn-mobile')
  ].filter(Boolean);
  const visitHint = document.getElementById('visit-hint');
  const visitHintClose = document.getElementById('visit-hint-close');
  const hintStorageKey = 'fetchlumo_story_hint_dismissed';
  const featureTabs = Array.from(document.querySelectorAll('.feature-tab'));
  const featurePanels = Array.from(document.querySelectorAll('.feature-panel'));
  const siteNavToggle = document.querySelector('[data-site-nav-toggle]');
  const siteNav = document.getElementById('site-nav');

  function siteMenuOpen() {
    return !!(siteNavToggle && siteNavToggle.getAttribute('aria-expanded') === 'true');
  }

  function setSiteMenuOpen(open) {
    if (!siteNavToggle || !siteNav) return;
    siteNavToggle.setAttribute('aria-expanded', open ? 'true' : 'false');
    siteNav.classList.toggle('is-open', open);
  }

  if (siteNavToggle && siteNav) {
    siteNavToggle.addEventListener('click', (event) => {
      event.stopPropagation();
      setSiteMenuOpen(!siteMenuOpen());
    });
    siteNav.addEventListener('click', (event) => {
      if (event.target.closest('a')) setSiteMenuOpen(false);
    });
    document.addEventListener('click', (event) => {
      if (!siteMenuOpen()) return;
      if (event.target.closest('.masthead')) return;
      setSiteMenuOpen(false);
    });
  }

  let active = -1;
  let scrollFrame = 0;
  let lastTrigger = null;

  function chapterIndex(hash) {
    return links.findIndex((link) => link.hash === hash);
  }

  function chapterTitle(chapter) {
    return chapter.dataset.title || chapter.id;
  }

  function buildContents() {
    contentsList.innerHTML = '';
    chapters.forEach((chapter, index) => {
      const li = document.createElement('li');
      const a = document.createElement('a');
      a.href = `#${chapter.id}`;
      a.dataset.index = String(index);
      const num = document.createElement('span');
      num.className = 'contents-num';
      num.textContent = String(index + 1).padStart(2, '0');
      const meta = document.createElement('span');
      meta.className = 'contents-meta';
      const title = document.createElement('strong');
      title.textContent = chapterTitle(chapter);
      const summary = document.createElement('small');
      summary.textContent = chapter.dataset.summary || '';
      meta.append(title, summary);
      a.append(num, meta);
      li.append(a);
      contentsList.append(li);
    });
  }

  function setChapter(index, historyMode) {
    const chapter = chapters[index];
    const hash = `#${chapter.id}`;

    if (location.hash !== hash) {
      if (historyMode === 'push') history.pushState(null, '', hash);
      else history.replaceState(null, '', hash);
    }
    if (active === index) return;

    for (const [position, section] of chapters.entries()) {
      const current = position === index;
      section.classList.toggle('is-active', current);
      if (current) links[position].setAttribute('aria-current', 'location');
      else links[position].removeAttribute('aria-current');
    }

    const contentsLinks = contentsList.querySelectorAll('a');
    contentsLinks.forEach((link, position) => {
      if (position === index) link.setAttribute('aria-current', 'location');
      else link.removeAttribute('aria-current');
    });

    active = index;

    if (stepIndicator) {
      stepIndicator.textContent = `${index + 1} / ${chapters.length} — ${chapterTitle(chapter)}`;
    }

    if (prev) {
      prev.hidden = index === 0;
      if (!prev.hidden) {
        const prevTitle = chapterTitle(chapters[index - 1]);
        prev.hash = chapters[index - 1].id;
        prev.setAttribute('aria-label', `Prev: ${prevTitle}`);
        prev.querySelector('.deck-btn-text').innerHTML =
          `<span class="deck-btn-label">Prev</span><span class="deck-btn-title">${prevTitle}</span>`;
      }
    }

    if (next) {
      next.hidden = index === chapters.length - 1;
      if (!next.hidden) {
        const nextTitle = chapterTitle(chapters[index + 1]);
        next.hash = chapters[index + 1].id;
        next.setAttribute('aria-label', `Next: ${nextTitle}`);
        next.querySelector('.deck-btn-text').innerHTML =
          `<span class="deck-btn-label">Next</span><span class="deck-btn-title">${nextTitle}</span>`;
      }
    }

    stream.style.setProperty('--progress', (index + 1) / chapters.length);
    stream.classList.add('is-flowing');
  }

  function goTo(index, historyMode, focus = false) {
    const chapter = chapters[index];
    setChapter(index, historyMode);
    chapter.scrollIntoView({ block: 'start', behavior: 'instant' });
    if (focus) chapter.focus({ preventScroll: true });
  }

  function followHash() {
    const index = chapterIndex(location.hash);
    goTo(index < 0 ? 0 : index, 'replace');
  }

  function followLink(event) {
    const link = event.target.closest('a');
    if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    const index = chapterIndex(link.hash);
    if (index < 0) return;
    event.preventDefault();
    goTo(index, 'push', true);
  }

  function getFocusableInDialog() {
    return Array.from(contentsDialog.querySelectorAll('a[href], button:not([disabled]), [tabindex]:not([tabindex="-1"])'));
  }

  function openContents(trigger) {
    lastTrigger = trigger;
    contentsDialog.hidden = false;
    contentsTriggers.forEach((btn) => btn.setAttribute('aria-expanded', 'true'));
    const activeItem = contentsList.querySelector('a[aria-current="location"]');
    if (activeItem) activeItem.scrollIntoView({ block: 'nearest' });
    contentsClose.focus();
  }

  function closeContents(restoreFocus = true) {
    if (contentsDialog.hidden) return;
    contentsDialog.hidden = true;
    contentsTriggers.forEach((btn) => btn.setAttribute('aria-expanded', 'false'));
    if (restoreFocus && lastTrigger) {
      lastTrigger.focus();
      lastTrigger = null;
    }
  }

  contentsTriggers.forEach((btn) => {
    btn.addEventListener('click', () => {
      if (contentsDialog.hidden) openContents(btn);
      else closeContents(true);
    });
  });

  contentsClose.addEventListener('click', () => closeContents(true));

  contentsDialog.addEventListener('click', (event) => {
    if (event.target === contentsDialog) closeContents(true);
  });

  contentsList.addEventListener('click', (event) => {
    const link = event.target.closest('a');
    if (!link) return;
    const index = Number(link.dataset.index);
    if (!Number.isNaN(index)) {
      event.preventDefault();
      closeContents(false);
      goTo(index, 'push', true);
    }
  });

  contentsDialog.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      closeContents(true);
      return;
    }
    if (event.key === 'Tab') {
      const focusable = getFocusableInDialog();
      if (!focusable.length) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && document.activeElement === first) {
        event.preventDefault();
        last.focus();
      } else if (!event.shiftKey && document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    }
  });

  function initHint() {
    if (!visitHint || !visitHintClose) return;
    let dismissed = false;
    try {
      dismissed = localStorage.getItem(hintStorageKey) === '1';
    } catch {
      dismissed = false;
    }
    if (!dismissed) {
      visitHint.hidden = false;
      document.body.classList.add('has-visit-hint');
    }
    visitHintClose.addEventListener('click', () => {
      visitHint.hidden = true;
      document.body.classList.remove('has-visit-hint');
      try {
        localStorage.setItem(hintStorageKey, '1');
      } catch {
      }
    });
  }

  function activateTab(tab) {
    const targetId = tab.getAttribute('aria-controls');
    featureTabs.forEach((t) => {
      const selected = t === tab;
      t.setAttribute('aria-selected', String(selected));
      t.tabIndex = selected ? 0 : -1;
    });
    featurePanels.forEach((panel) => {
      panel.hidden = panel.id !== targetId;
    });
  }

  featureTabs.forEach((tab, idx) => {
    tab.addEventListener('click', () => activateTab(tab));
    tab.addEventListener('keydown', (event) => {
      if (event.key === 'ArrowRight' || event.key === 'ArrowLeft') {
        event.preventDefault();
        const dir = event.key === 'ArrowRight' ? 1 : -1;
        const nextIdx = (idx + dir + featureTabs.length) % featureTabs.length;
        activateTab(featureTabs[nextIdx]);
        featureTabs[nextIdx].focus();
      }
    });
  });

  function syncMotionToggle() {
    motionToggle.hidden = reducedMotion.matches;
  }

  nav.addEventListener('click', followLink);
  if (prev) prev.addEventListener('click', followLink);
  if (next) next.addEventListener('click', followLink);
  motionToggle.addEventListener('click', () => {
    const paused = comparison.classList.toggle('is-paused');
    motionToggle.textContent = paused ? 'Resume animation' : 'Pause animation';
  });
  reducedMotion.addEventListener('change', syncMotionToggle);
  syncMotionToggle();
  stream.addEventListener('animationend', () => stream.classList.remove('is-flowing'));
  window.addEventListener('hashchange', followHash);

  document.addEventListener('keydown', (event) => {
    if (!contentsDialog.hidden) return;
    if (siteMenuOpen()) {
      if (event.key === 'Escape') {
        event.preventDefault();
        setSiteMenuOpen(false);
        if (siteNavToggle) siteNavToggle.focus();
      }
      return;
    }
    if (event.defaultPrevented || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
    if (event.target.closest('input, textarea, select, button, [contenteditable]')) return;

    let index;
    switch (event.key) {
      case 'ArrowRight':
      case 'ArrowDown':
      case 'PageDown':
      case ' ':
        index = Math.min(active + 1, chapters.length - 1);
        break;
      case 'ArrowLeft':
      case 'ArrowUp':
      case 'PageUp':
        index = Math.max(active - 1, 0);
        break;
      case 'Home':
        index = 0;
        break;
      case 'End':
        index = chapters.length - 1;
        break;
      default:
        return;
    }

    event.preventDefault();
    if (index !== active || event.key === 'Home' || event.key === 'End') goTo(index, 'push', true);
  });

  function syncWithScroll() {
    scrollFrame = 0;
    const middle = document.documentElement.clientHeight / 2;
    const index = chapters.findIndex((chapter) => {
      const bounds = chapter.getBoundingClientRect();
      return bounds.top <= middle && bounds.bottom > middle;
    });
    if (index >= 0 && index !== active) setChapter(index, 'replace');
  }

  buildContents();
  initHint();
  history.scrollRestoration = 'manual';
  followHash();

  window.addEventListener('scroll', () => {
    if (!scrollFrame) scrollFrame = requestAnimationFrame(syncWithScroll);
  }, { passive: true });
})();

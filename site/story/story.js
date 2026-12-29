(() => {
  const chapters = Array.from(document.querySelectorAll('.chapter'));
  const nav = document.querySelector('.chapter-nav');
  const links = Array.from(nav.querySelectorAll('a'));
  const next = document.querySelector('.deck-next');
  const stream = document.querySelector('.stream');
  const comparison = document.querySelector('.comparison');
  const motionToggle = comparison.querySelector('.motion-toggle');
  const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)');
  let active = -1;
  let scrollFrame = 0;

  function chapterIndex(hash) {
    return links.findIndex((link) => link.hash === hash);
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

    active = index;
    next.hidden = index === chapters.length - 1;
    if (!next.hidden) next.hash = chapters[index + 1].id;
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

  function syncMotionToggle() {
    motionToggle.hidden = reducedMotion.matches;
  }

  nav.addEventListener('click', followLink);
  next.addEventListener('click', followLink);
  motionToggle.addEventListener('click', () => {
    const paused = comparison.classList.toggle('is-paused');
    motionToggle.textContent = paused ? 'Resume animation' : 'Pause animation';
  });
  reducedMotion.addEventListener('change', syncMotionToggle);
  syncMotionToggle();
  stream.addEventListener('animationend', () => stream.classList.remove('is-flowing'));
  window.addEventListener('hashchange', followHash);

  document.addEventListener('keydown', (event) => {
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

  history.scrollRestoration = 'manual';
  followHash();

  // Track the center of the viewport even when a long chapter is between snap points.
  window.addEventListener('scroll', () => {
    if (!scrollFrame) scrollFrame = requestAnimationFrame(syncWithScroll);
  }, { passive: true });
})();

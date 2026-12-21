/** File extensions used by the download capture policy. */

export function extOf(nameOrUrl) {
  let base = (nameOrUrl || "").split(/[?#]/)[0];
  try {
    if (/^https?:\/\//i.test(base)) {
      base = new URL(base).pathname;
    }
  } catch {
    /* plain filename */
  }
  const slash = base.lastIndexOf("/");
  const leaf = slash >= 0 ? base.slice(slash + 1) : base;
  const dot = leaf.lastIndexOf(".");
  if (dot <= 0) return "";
  return leaf.slice(dot + 1).toLowerCase();
}

export function urlHasKnownExtension(url) {
  return extOf(url) !== "";
}

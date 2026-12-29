/* ------------------------------------------------------------------
 * Payment configuration
 *
 * Every payment URL used by this page lives in this object.
 * sponsorsEnabled defaults to false because GitHub Sponsors is not
 * approved yet. Set it to true only after
 * https://github.com/sponsors/Darkhorse31 is live.
 *
 * Do not add other payment accounts (UPI, email, Stripe, or similar)
 * until they actually exist.
 * ------------------------------------------------------------------ */
var SPONSOR_CONFIG = {
  sponsorsEnabled: false,
  payments: {
    githubSponsors: "https://github.com/sponsors/Darkhorse31"
  },
  links: {
    repo: "https://github.com/Darkhorse31/fetchlumo",
    issues: "https://github.com/Darkhorse31/fetchlumo/issues",
    contributing: "https://github.com/Darkhorse31/fetchlumo/blob/main/CONTRIBUTING.md"
  },
  /* Empty on purpose. Add { name, url, tier } only for real sponsors. */
  supporters: []
};

(function () {
  "use strict";

  var config = SPONSOR_CONFIG;
  var enabled = !!config.sponsorsEnabled;
  var payUrl = config.payments && config.payments.githubSponsors;
  var repoUrl = (config.links && config.links.repo) || "https://github.com/Darkhorse31/fetchlumo";

  var toggle = document.querySelector("[data-nav-toggle]");
  var nav = document.getElementById("site-nav");
  function setNavOpen(open) {
    if (!toggle || !nav) return;
    toggle.setAttribute("aria-expanded", open ? "true" : "false");
    nav.classList.toggle("is-open", open);
  }
  if (toggle && nav) {
    toggle.addEventListener("click", function () {
      setNavOpen(toggle.getAttribute("aria-expanded") !== "true");
    });
    nav.addEventListener("click", function (event) {
      if (event.target.closest("a")) setNavOpen(false);
    });
    document.addEventListener("keydown", function (event) {
      if (event.key === "Escape" && toggle.getAttribute("aria-expanded") === "true") {
        setNavOpen(false);
        toggle.focus();
      }
    });
  }

  var notices = document.querySelectorAll("[data-sponsor-notice]");
  for (var n = 0; n < notices.length; n++) {
    notices[n].hidden = enabled;
  }

  var closingTitle = document.querySelector("[data-closing-title]");
  var closingLead = document.querySelector("[data-closing-lead]");
  if (enabled) {
    if (closingTitle) closingTitle.textContent = "Keep Fetchlumo independent.";
    if (closingLead) {
      closingLead.textContent = "Choose a suggested monthly amount on GitHub Sponsors. Every feature stays free for everyone.";
    }
  } else {
    if (closingTitle) closingTitle.textContent = "Follow Fetchlumo until sponsorships open";
    if (closingLead) {
      closingLead.textContent = "Star the repository on GitHub to follow releases and hear when sponsorships open.";
    }
  }

  var ctas = document.querySelectorAll("[data-pay-cta]");
  for (var i = 0; i < ctas.length; i++) {
    var cta = ctas[i];
    if (enabled && payUrl) {
      cta.setAttribute("href", payUrl);
      cta.textContent = "Sponsor on GitHub";
      cta.setAttribute("data-pay-state", "enabled");
    } else {
      cta.setAttribute("href", repoUrl);
      cta.textContent = "Star the repository";
      cta.setAttribute("data-pay-state", "pending");
    }
  }

  var tierCtas = document.querySelectorAll("[data-tier-cta]");
  for (var t = 0; t < tierCtas.length; t++) {
    var tierCta = tierCtas[t];
    if (enabled && payUrl) {
      var link = document.createElement("a");
      link.className = "btn " + (tierCta.getAttribute("data-tier-style") === "lead" ? "btn-primary" : "btn-quiet");
      link.href = payUrl;
      link.textContent = "Sponsor on GitHub";
      link.setAttribute("data-tier-cta", "");
      link.setAttribute("data-pay-state", "enabled");
      if (tierCta.getAttribute("data-tier-style")) {
        link.setAttribute("data-tier-style", tierCta.getAttribute("data-tier-style"));
      }
      tierCta.replaceWith(link);
    } else {
      tierCta.disabled = true;
      tierCta.setAttribute("aria-disabled", "true");
      tierCta.textContent = "Sponsorship opening soon";
      tierCta.setAttribute("data-pay-state", "pending");
    }
  }

  var empty = document.querySelector("[data-supporters-empty]");
  var list = document.querySelector("[data-supporters-list]");
  var people = Array.isArray(config.supporters) ? config.supporters : [];
  if (!list || !empty) return;

  list.textContent = "";
  if (!people.length) {
    empty.hidden = false;
    list.hidden = true;
    return;
  }

  empty.hidden = true;
  list.hidden = false;
  for (var s = 0; s < people.length; s++) {
    var person = people[s] || {};
    var name = String(person.name || "").trim();
    if (!name) continue;
    var item = document.createElement("li");
    if (person.url) {
      var supporterLink = document.createElement("a");
      supporterLink.href = person.url;
      supporterLink.textContent = name;
      item.appendChild(supporterLink);
    } else {
      item.textContent = name;
    }
    if (person.tier) {
      var tier = document.createElement("span");
      tier.className = "supporter-tier";
      tier.textContent = person.tier;
      item.appendChild(tier);
    }
    list.appendChild(item);
  }

  if (!list.children.length) {
    empty.hidden = false;
    list.hidden = true;
  }
})();

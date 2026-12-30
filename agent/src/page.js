// Runs in a world of its own inside the page: the page cannot see or change it.
(() => {
  if (globalThis.hk) return;
  const refs = [];
  const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
  const view = (e) => e.ownerDocument.defaultView || window;
  // Position in the whole page, also inside frames of the same site.
  const rect = (e) => {
    let { left, top, width, height } = e.getBoundingClientRect();
    for (let f = view(e).frameElement; f; f = view(f).frameElement) {
      const r = f.getBoundingClientRect();
      left += r.left + f.clientLeft;
      top += r.top + f.clientTop;
    }
    return { x: left, y: top, w: width, h: height };
  };
  const visible = (e) => {
    const r = e.getBoundingClientRect();
    if (r.width < 1 || r.height < 1) return false;
    const s = view(e).getComputedStyle(e);
    return s.visibility !== "hidden" && s.display !== "none" && s.opacity !== "0";
  };
  const roots = () => {
    const all = [document];
    for (let i = 0; i < all.length && all.length < 200; i++) {
      for (const e of all[i].querySelectorAll("*")) {
        if (e.shadowRoot) all.push(e.shadowRoot);
        else if (e.tagName === "IFRAME" || e.tagName === "FRAME") {
          try {
            if (e.contentDocument) all.push(e.contentDocument);
          } catch {}
        }
      }
    }
    return all;
  };
  const every = (selector) => roots().flatMap((r) => [...r.querySelectorAll(selector)]);
  const ROLES = { A: "link", BUTTON: "button", SELECT: "combobox", TEXTAREA: "edit", SUMMARY: "button", OPTION: "listitem", IMG: "image", LABEL: "text", LI: "listitem" };
  const role = (e) => {
    const r = e.getAttribute("role");
    if (r) return { textbox: "edit", searchbox: "edit", tab: "tabitem", option: "listitem", switch: "checkbox", img: "image", heading: "text" }[r] || r;
    if (e.tagName === "INPUT") return { checkbox: "checkbox", radio: "radio", button: "button", submit: "button", reset: "button", image: "button", range: "slider", file: "button" }[e.type] || "edit";
    if (e.isContentEditable) return "edit";
    return ROLES[e.tagName] || "text";
  };
  const name = (e) => {
    const by = e.getAttribute("aria-labelledby");
    if (by) {
      const t = clean(by.split(/\s+/).map((i) => e.getRootNode().getElementById?.(i)?.textContent).join(" "));
      if (t) return t;
    }
    const button = e.tagName === "INPUT" && ["submit", "button", "reset"].includes(e.type);
    const field = ["INPUT", "SELECT", "TEXTAREA"].includes(e.tagName) || e.isContentEditable;
    return clean(
      e.getAttribute("aria-label") ||
        (e.labels && [...e.labels].map((l) => l.innerText).join(" ")) ||
        (button && (e.value || e.type)) ||
        (!field && e.innerText) ||
        e.getAttribute("placeholder") ||
        e.getAttribute("alt") ||
        e.getAttribute("title") ||
        e.querySelector?.("img[alt],svg title")?.getAttribute?.("alt") ||
        e.querySelector?.("svg title")?.textContent ||
        (field && e.name) ||
        "",
    ).slice(0, 300);
  };
  const about = (e) => {
    refs.push(new WeakRef(e));
    const password = e.type === "password";
    const box = role(e) === "checkbox" || role(e) === "radio";
    return {
      i: refs.length - 1,
      name: name(e),
      role: role(e),
      value: password ? null : e.tagName === "SELECT" ? clean([...e.selectedOptions].map((o) => o.label).join(", ")) : box ? null : typeof e.value === "string" && e.tagName !== "BUTTON" && e.tagName !== "LI" ? e.value.slice(0, 2000) : null,
      on: box ? (typeof e.checked === "boolean" ? e.checked : e.getAttribute("aria-checked") === "true") : null,
      enabled: !(e.disabled || e.getAttribute("aria-disabled") === "true"),
      password,
    };
  };
  const USEFUL = "a[href],button,input:not([type=hidden]),select,textarea,summary,[role=button],[role=link],[role=checkbox],[role=radio],[role=tab],[role=menuitem],[role=option],[role=switch],[role=textbox],[role=combobox],[role=searchbox],[contenteditable=''],[contenteditable=true],[onclick]";
  const get = (i) => {
    const e = refs[i]?.deref();
    return e && e.isConnected ? e : null;
  };
  const same = (r, want) => r === want || (want === "button" && r === "link") || (want === "edit" && r === "combobox");
  globalThis.hk = {
    // The best element for a target, or null.
    find(t) {
      if (t.selector) {
        const all = every(t.selector);
        const e = t.index != null ? all[t.index] : all.find(visible) || all[0];
        return e ? about(e) : null;
      }
      const want = (t.name || "").toLowerCase().trim();
      const id = t.id;
      let all = every(t.role || id ? "*" : USEFUL).filter((e) => (!id || e.id === id) && (!t.role || same(role(e), t.role)) && visible(e));
      if (want) {
        const named = all.map((e) => [e, name(e).toLowerCase()]);
        const exact = named.filter((x) => x[1] === want);
        all = (exact.length ? exact : named.filter((x) => x[1].includes(want)).sort((a, b) => (t.index == null ? a[1].length - b[1].length : 0))).map((x) => x[0]);
        if (!all.length && !t.role) {
          // Any text on the page, the innermost element that has it.
          all = every("*").filter((e) => clean(e.innerText).toLowerCase().includes(want) && ![...e.children].some((c) => clean(c.innerText).toLowerCase().includes(want)) && visible(e));
        }
      }
      const e = all[t.index || 0];
      return e ? about(e) : null;
    },
    known: (i) => (get(i) ? about(get(i)) : null),
    // Scrolls an element into view and says where to click it, and what covers it.
    place(i) {
      const e = get(i);
      if (!e) return null;
      let r = rect(e);
      if (r.x < 0 || r.y < 0 || r.x + r.w > innerWidth || r.y + r.h > innerHeight) {
        e.scrollIntoView({ block: "center", inline: "center", behavior: "instant" });
        r = rect(e);
      }
      // A link over two lines has empty space in its middle.
      const line = e.getClientRects()[0];
      const own = e.getBoundingClientRect();
      const dx = line ? line.left - own.left + line.width / 2 : r.w / 2;
      const dy = line ? line.top - own.top + line.height / 2 : r.h / 2;
      const x = Math.min(Math.max(r.x + dx, 0), innerWidth - 1);
      const y = Math.min(Math.max(r.y + dy, 0), innerHeight - 1);
      const local = e.getRootNode().elementFromPoint?.(own.left + dx, own.top + dy);
      const label = e.labels && [...e.labels].some((l) => l.contains(local));
      const covered = local && !e.contains(local) && !local.contains(e) && !label ? clean(name(local) || local.tagName.toLowerCase()).slice(0, 80) : null;
      return { x, y, covered, animated: e.getAnimations?.({ subtree: false }).some((a) => a.playState === "running" && a.effect?.getTiming().iterations !== Infinity) || false };
    },
    focus(i, clear) {
      const e = get(i);
      if (!e) return false;
      e.focus();
      if (clear) {
        if (e.select) e.select();
        else view(e).getSelection().selectAllChildren(e);
      } else if (typeof e.value === "string" && e.setSelectionRange) {
        try {
          e.setSelectionRange(e.value.length, e.value.length);
        } catch {}
      }
      return true;
    },
    text(i) {
      const e = get(i);
      if (!e) return null;
      if (e.type === "password") return { password: true };
      const v = e.tagName === "SELECT" ? [...e.selectedOptions].map((o) => o.label).join(", ") : typeof e.value === "string" && e.tagName !== "LI" ? e.value : e.innerText;
      return { text: (v || name(e)).slice(0, 50000) };
    },
    set(i, value) {
      const e = get(i);
      if (!e) return null;
      if (e.tagName === "SELECT") {
        const w = value.toLowerCase().trim();
        const o = [...e.options].find((o) => o.label.toLowerCase().trim() === w || o.value === value) || [...e.options].find((o) => o.label.toLowerCase().includes(w));
        if (!o) return { error: "There is no such choice. There are: " + [...e.options].slice(0, 30).map((o) => o.label).join(", ") };
        e.value = o.value;
      } else if (e.isContentEditable) e.textContent = value;
      else if (typeof e.value === "string") {
        // Frameworks notice only what goes through the original setter.
        Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), "value").set.call(e, value);
      } else return { error: "This element has no value." };
      e.dispatchEvent(new Event("input", { bubbles: true }));
      e.dispatchEvent(new Event("change", { bubbles: true }));
      return {};
    },
    list(filter, limit) {
      const f = (filter || "").toLowerCase();
      const seen = every(USEFUL + ",h1,h2,h3,[role=heading],[role=alert],[role=status]").filter(visible);
      const all = seen.filter((e) => !f || name(e).toLowerCase().includes(f) || String(e.value || "").toLowerCase().includes(f));
      const near = (e) => {
        const r = rect(e);
        return r.y + r.h > 0 && r.y < innerHeight;
      };
      // What can be seen now comes first.
      const order = [...all.filter(near), ...all.filter((e) => !near(e))];
      return { total: all.length, items: order.slice(0, limit).map(about) };
    },
  };
})();

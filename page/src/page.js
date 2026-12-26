// Mailroom's own script, in a world that the mail can't reach. It runs in
// the page and in the frame of every message. With scripts off for the mail,
// WebKit calls no listeners and no timers, only this and size observers.
if (window === top) {
  const load = Number(document.body.dataset.load);
  const tell = (said) => webkit.messageHandlers.mailroom.postMessage(JSON.stringify({ load, ...said }));
  const articles = () => [...document.querySelectorAll("article")];
  let last = "", at = 0;

  // Where everything is, when that has changed.
  window.lay = () => {
    const box = (e) => {
      const r = e.getBoundingClientRect();
      return [r.left, r.top + scrollY, r.width, r.height];
    };
    const parts = articles().map((a) => {
      const [, top, , height] = box(a);
      const mail = a.querySelector(".mail");
      return { top, height, over: mail ? Math.max(0, mail.scrollWidth - mail.clientWidth) : 0 };
    });
    const things = [...document.querySelectorAll("[data-act]")].filter((e) => e.offsetParent).map((e) => ({ act: e.dataset.act, name: e.dataset.name ?? e.textContent, at: box(e) }));
    const said = JSON.stringify({ height: document.documentElement.scrollHeight, parts, things });
    if (said !== last) tell({ laid: JSON.parse((last = said)) });
  };

  // Everything has come, so everything is measured once more.
  window.whole = () => {
    document.querySelectorAll("iframe").forEach(fit);
    lay();
    tell({ whole: true });
  };

  window.put = (id, html) => {
    const old = document.getElementById(id);
    if (!old) return;
    old.outerHTML = html;
    lay();
  };

  window.go = (to) => {
    scrollTo(0, to);
    at = scrollY;
  };

  // WebKit moves the page by itself while words are selected or found.
  window.moved = () => {
    if (Math.abs(scrollY - at) >= 1) tell({ at: (at = scrollY) });
  };

  // What is chosen, in whichever message.
  window.words = () => {
    const windows = [window, ...[...document.querySelectorAll("iframe")].map((f) => f.contentWindow)];
    const chosen = windows.map((w) => w?.getSelection()?.toString() ?? "").find((s) => s.trim());
    tell({ words: (chosen ?? "").slice(0, 20000) });
  };

  window.pan = (part, to) => {
    const mail = articles()[part]?.querySelector(".mail");
    if (mail) mail.scrollLeft = to;
  };

  // A link to a place in the same message: how far down that is. Or our own
  // sign for the text that was quoted.
  window.seek = (part, name) => {
    const frame = articles()[part]?.querySelector("iframe");
    const doc = frame?.contentDocument;
    if (name === "mailroom-quoted" && frame.contentWindow.quoted) return frame.contentWindow.quoted();
    const place = doc?.getElementById(name) ?? doc?.getElementsByName(name)[0];
    if (place) tell({ seek: scrollY + frame.getBoundingClientRect().top + place.getBoundingClientRect().top });
  };

  // Gives a message the height it needs. It is measured in a frame without
  // height, because some mail is as high as whatever it is in.
  window.fit = (frame) => {
    const doc = frame.contentDocument?.documentElement;
    const room = frame.parentElement;
    if (!doc || !frame.clientWidth) return;
    const asked = Number(frame.dataset.zoom) || 1;
    const top = scrollY;
    frame.style.height = "0";
    frame.style.width = "100%";
    doc.style.removeProperty("zoom");
    const width = frame.clientWidth;
    const wide = doc.scrollWidth;
    // Mail that is made for a wider window shrinks, down to half its size.
    // Below that it can't be read, and has to be moved to the side. So has
    // what someone made larger.
    const fits = wide > width + 1 ? Math.max(0.5, width / wide) : 1;
    if (fits * asked !== 1) doc.style.setProperty("zoom", fits * asked, "important");
    if (asked > 1 && doc.scrollWidth > width + 1) frame.style.width = doc.scrollWidth + "px";
    frame.style.height = Math.ceil(Math.max(doc.scrollHeight, doc.getBoundingClientRect().height)) + "px";
    if (scrollY !== top) scrollTo(0, top);
    lay();
  };

  // Cuts the page into sheets for paper. No line of words is cut, and no
  // picture that fits on a sheet.
  window.sheets = () => {
    const high = innerHeight, words = [], whole = [];
    const end = Math.ceil(document.body.getBoundingClientRect().bottom + scrollY);
    // (So the last one can come up to the top of the view too.)
    document.body.style.paddingBottom = high + "px";
    const read = (doc, left, top) => {
      for (const e of doc.querySelectorAll("img, .paper, .chip")) {
        const r = e.getBoundingClientRect();
        if (r.height) whole.push([r.top + top, r.bottom + top]);
      }
      const all = doc.createTreeWalker(doc.body ?? doc, NodeFilter.SHOW_TEXT), range = doc.createRange();
      for (let n; (n = all.nextNode()); ) {
        // (What “…” stands for isn't there to read.)
        const ends = doc === document ? n.parentElement.closest("p")?.getBoundingClientRect().right : undefined;
        for (const word of n.data.matchAll(/\S+/g)) {
          range.setStart(n, word.index);
          range.setEnd(n, word.index + word[0].length);
          const places = [...range.getClientRects()].filter((r) => r.width > 0 && r.height > 4 && !(r.right > ends + 1));
          for (const r of places) whole.push([r.top + top, r.bottom + top]);
          if (places[0]) words.push({ text: word[0], x: places[0].left + left, y: places[0].top + top, high: places[0].height });
        }
      }
    };
    read(document, 0, scrollY);
    for (const f of document.querySelectorAll("iframe")) {
      const at = f.getBoundingClientRect();
      if (at.height && f.contentDocument) read(f.contentDocument, at.left, at.top + scrollY);
    }
    // (Who wrote something never stands at the foot by itself.)
    for (const h of document.querySelectorAll("article:not(.folded) > .head")) {
      const r = h.getBoundingClientRect();
      whole.push([r.top + scrollY - 1, r.bottom + scrollY + 40]);
    }
    const cut = [];
    for (let from = 0; from < end && cut.length < 300; ) {
      let to = Math.min(from + high, end);
      for (let over; to < end && (over = whole.find(([a, b]) => a < to - 0.5 && b > to + 0.5 && a > from + high / 4)); ) to = Math.floor(over[0]);
      cut.push({ top: from, high: to - from, words: words.filter((w) => w.y >= from - 0.5 && w.y < to - 0.5).map((w) => ({ ...w, y: w.y - from })) });
      from = to;
    }
    tell({ sheets: cut });
  };

  const watch = new ResizeObserver(() => lay());
  watch.observe(document.body);
} else if (frameElement) {
  const frame = frameElement;
  // Text that was quoted from the message before folds into one sign, when
  // something stands above it and nothing below.
  const quotes = ".gmail_quote_container, .gmail_quote, .yahoo_quoted, .protonmail_quote, .moz-cite-prefix, #divRplyFwdMsg, #appendonsend, #mail-editor-reference-message-container, blockquote[type=cite]";
  const words = (range) => {
    const inside = range.cloneContents();
    inside.querySelectorAll?.("style, script, title").forEach((e) => e.remove());
    return inside.textContent.trim().length > 0 || inside.querySelector?.("img") != null;
  };
  const fold = () => {
    const body = document.body;
    if (!body || "whole" in frame.dataset) return;
    for (const quote of document.querySelectorAll(quotes)) {
      const before = document.createRange(), after = document.createRange();
      before.setStart(body, 0);
      before.setEndBefore(quote);
      // (These two stand before the quote, as brothers of it.)
      const rest = quote.matches(".moz-cite-prefix, #divRplyFwdMsg, #appendonsend");
      after.setStartAfter(quote);
      after.setEnd(body, body.childNodes.length);
      if (!words(before)) return;
      if (!rest && words(after)) continue;
      if (/^\s*(-{3,}|_{3,})?\s*(forwarded message|begin forwarded|doorgestuurd|weitergeleitete|mensaje reenviado)/i.test(quote.textContent)) return;
      let hidden = [quote];
      if (rest) for (let e = quote.nextSibling; e; e = e.nextSibling) hidden.push(e);
      hidden = hidden.map((e) => {
        if (e.nodeType === 1) return e;
        const span = document.createElement("span");
        e.replaceWith(span);
        span.append(e);
        return span;
      });
      const sign = document.createElement("a");
      sign.href = "#mailroom-quoted";
      sign.textContent = "•••";
      sign.title = frame.dataset.quoted ?? "";
      sign.style.cssText = "all:initial;display:inline-block;margin:8px 0 2px;padding:0 7px;border-radius:7px;background:#80889040;color:#68707c;font:700 9px/14px sans-serif;letter-spacing:1px;cursor:default";
      if (frame.dataset.out) {
        // (On paper nobody can click a sign.)
        sign.textContent = frame.dataset.out;
        sign.style.cssText = "all:initial;color:#68707c;font:italic 11px/16px sans-serif";
      }
      let shows = true;
      window.quoted = () => {
        shows = !shows;
        for (const e of hidden) shows ? e.style.removeProperty("display") : e.style.setProperty("display", "none", "important");
      };
      quoted();
      const place = document.createElement("div");
      place.style.cssText = "all:initial;display:block";
      place.append(sign);
      hidden[0].before(place);
      return;
    }
  };
  fold();
  // (On paper there is no later.)
  if (parent.document.body.classList.contains("print")) for (const i of document.images) i.loading = "eager";
  // WebKit asks about a link before it checks our policy for frames only when
  // the link wants a window of its own.
  for (const link of document.querySelectorAll("a, area")) link.setAttribute("target", "_blank");
  let wide = 0, high = 0;
  const seen = () => {
    // (The height that `fit` gives sets this off again.)
    const doc = document.documentElement;
    const now = [frame.parentElement.clientWidth, doc.scrollHeight];
    if (now[0] === wide && now[1] === high) return;
    parent.fit(frame);
    [wide, high] = [frame.parentElement.clientWidth, doc.scrollHeight];
  };
  const watch = new ResizeObserver(seen);
  watch.observe(document.documentElement);
  if (document.body) watch.observe(document.body);
  seen();
}

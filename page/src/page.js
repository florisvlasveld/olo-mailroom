// Mailroom's own script, in a world that the mail can't reach. It runs in
// the page and in the frame of every message. With scripts off for the mail,
// WebKit calls no listeners and no timers, only this and size observers.
if (window === top) {
  const load = Number(document.body.dataset.load);
  const tell = (said) => webkit.messageHandlers.mailroom.postMessage(JSON.stringify({ load, ...said }));
  const articles = () => [...document.querySelectorAll("article")];
  let last = "", at = 0;

  // The links of the mail itself: what they say, where they lead and where a
  // click lands on them. (A link over two lines isn't in the middle of both,
  // and one around a picture is as high as a line.)
  const links = () => {
    const all = [];
    for (const frame of document.querySelectorAll("iframe")) {
      const { left, top } = frame.getBoundingClientRect();
      if (!frame.clientHeight || !frame.contentDocument) continue;
      for (const a of frame.contentDocument.querySelectorAll("a[href]")) {
        if (all.length === 500) return all;
        if (!a.checkVisibility({ visibilityProperty: true, opacityProperty: true })) continue;
        const size = (r) => r.width * r.height;
        const r = [a, ...a.querySelectorAll("*")].flatMap((e) => [...e.getClientRects()]).reduce((r, s) => (r && size(r) >= size(s) ? r : s), null);
        if (!r || r.width < 2 || r.height < 2) continue;
        const said = [a.innerText, a.querySelector("img[alt]")?.alt, a.title].map((s) => s?.replace(/\s+/g, " ").trim()).find(Boolean) ?? "";
        all.push({ name: a.hash === "#mailroom-quoted" ? a.title : said.slice(0, 200), to: a.href, at: [left + r.left, top + scrollY + r.top, r.width, r.height] });
      }
    }
    return all;
  };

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
    const said = JSON.stringify({ height: document.documentElement.scrollHeight, parts, things, links: links() });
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
    const high = old.querySelector("iframe")?.style.height;
    old.outerHTML = html;
    // (Until its mail has come, a message is as high as before. Else the page
    // is short for a moment, and whoever was further down is at its top.)
    const frame = document.getElementById(id)?.querySelector("iframe");
    if (high && frame) frame.style.height = high;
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

  // Select All is about a message, also before one was clicked: about the one
  // that shows most.
  window.enter = () => {
    if (document.activeElement?.matches("iframe")) return;
    const seen = (f) => {
      const r = f.getBoundingClientRect();
      return Math.min(r.bottom, innerHeight) - Math.max(r.top, 0);
    };
    const frames = [...document.querySelectorAll("iframe")].sort((a, b) => seen(b) - seen(a));
    frames[0]?.contentWindow.focus();
  };

  // The file that was clicked.
  window.choose = (act) => {
    for (const e of document.querySelectorAll(".paper")) e.classList.toggle("chosen", e.dataset.act === act);
  };

  window.pan = (part, to) => {
    const mail = articles()[part]?.querySelector(".mail");
    if (!mail) return;
    mail.scrollLeft = to;
    lay();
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

  // The lines that programs write above a mail that is passed on, and what
  // each of them is.
  const names = {
    from: "from|van|von|de|da|od|fra|från|от|差出人|寄件者|发件人|보낸 사람|보낸사람|प्रेषक",
    date: "date|sent|datum|verzonden|gesendet|enviado|enviada|enviado el|inviato|data|fecha|envoyé|skickat|sendt|wysłano|дата|отправлено|日付|日時|送信日時|日期|发送时间|寄件日期|傳送時間|날짜|보낸 날짜|दिनांक|तारीख",
    subject: "subject|onderwerp|betreff|objet|asunto|oggetto|assunto|temat|ämne|emne|тема|件名|主题|主題|主旨|제목|विषय",
    to: "to|aan|an|à|a|para|do|till|til|кому|宛先|收件人|收件者|받는 사람|받는사람|प्राप्तकर्ता|प्रति",
    cc: "cc|copia|kopie|kopia|копия|抄送|副本|참조",
  };
  const kinds = new Map(Object.entries(names).flatMap(([kind, all]) => all.split("|").map((name) => [name, kind])));
  const passed = /forwarded message|begin forwarded|doorgestuurd|weitergeleitete|weergeleitet|reenviado|message transféré|messaggio inoltrato|inizio messaggio inoltrato|mensagem encaminhada|пересылаемое|пересланное|転送|전달된|转发|轉寄|轉發|फ़ॉरवर्ड|vidarebefordrat|videresendt/i;

  // The lines of a mail one by one, as they stand under each other, each with
  // where it begins and ends.
  function* lines(root) {
    const blocks = /^(address|article|blockquote|center|div|dl|dd|dt|fieldset|footer|form|h[1-6]|header|hr|li|ol|p|pre|section|table|tbody|tr|ul)$/i;
    let now = null, seen = 0;
    const walk = function* (node) {
      if (node.nodeType === 3) {
        const kept = /pre/.test(getComputedStyle(node.parentElement).whiteSpace);
        for (const piece of kept ? node.data.matchAll(/[^\n]+|\n/g) : [Object.assign([node.data], { index: 0 })]) {
          if (piece[0] === "\n") {
            if (now) yield now;
            now = null;
          } else {
            now ??= { text: "", from: [node, piece.index] };
            now.text += piece[0];
            now.to = [node, piece.index + piece[0].length];
          }
        }
        return;
      }
      if (node.nodeType !== 1 || /^(style|script|title|head|template)$/i.test(node.tagName) || ++seen > 4000) return;
      const apart = node.tagName === "BR" || blocks.test(node.tagName);
      if (apart && now) {
        yield now;
        now = null;
      }
      for (const inside of [...node.childNodes]) yield* walk(inside);
      if (apart && now) {
        yield now;
        now = null;
      }
    };
    yield* walk(root);
    if (now) yield now;
  }

  // What stands above a mail that is passed on: who wrote it, when and to
  // whom. Nothing when it can't be read, or when this is an answer.
  const above = (root) => {
    let title = null, found = null, open = null, unsure = null;
    const good = () => found && found.from && (found.date !== undefined) + (found.subject !== undefined) + (found.to !== undefined) > 1;
    for (const line of lines(root)) {
      const text = line.text.replace(/[\s*]+/g, " ").trim();
      if (!text) continue;
      const [, name, said] = text.match(/^([^:：]{1,20}?) ?[:：] ?(.*)$/) ?? [];
      const kind = name && kinds.get(name.toLowerCase());
      if (kind && !(found && kind in found)) {
        found ??= { begin: (title ?? line).from, title: !!title, more: [] };
        // (What stood between two of them was the rest of a long line, or
        // something else about the mail.)
        if (unsure?.name) found.more.push(unsure.text);
        else if (unsure) found[open] += " " + unsure.text;
        found[kind] = said;
        found.end = line.to;
        [open, unsure] = [kind, null];
      } else if (found && !unsure && /^(to|cc)$/.test(open) && /[,;]$/.test(found[open])) {
        found[open] += " " + text;
        found.end = line.to;
      } else if (found && !unsure) {
        unsure = { name, text };
      } else if (good()) {
        break;
      } else {
        found = open = unsure = null;
        title = text.length < 80 && passed.test(text) ? line : null;
      }
    }
    return good() && (found.title || frame.dataset.passed === "true") ? found : null;
  };

  // A mail that was passed on gets a card of its own, with who wrote it above
  // it. Says whether this is one, also when that can't be read.
  const card = () => {
    const body = document.body, { passed: is } = frame.dataset;
    // (In an answer it is what was answered that was passed on.)
    if (!body || is === "false" || !(is || passed.test(body.textContent))) return false;
    const found = above(body);
    if (!found) return !!is;
    const range = document.createRange();
    range.setStart(...found.begin);
    range.setEnd(...found.end);
    // Up to the end of what holds it, or of the mail.
    const holds = [...document.querySelectorAll(quotes + ", .moz-forward-container")].find((q) => q.contains(found.begin[0]) && q.contains(found.end[0]) && !q.matches("#divRplyFwdMsg, .moz-cite-prefix"));
    range.deleteContents();
    range.setEnd(holds ?? body, (holds ?? body).childNodes.length);
    const inside = range.extractContents();

    const look = getComputedStyle(parent.document.documentElement);
    const own = !!frame.closest(".designed");
    const [ink, quiet, line, ground] = own ? ["#1c1c1c", "#666", "#d4d4d4", "#fff"] : ["--ink", "--quiet", "--line", "--paper"].map((n) => look.getPropertyValue(n));
    const make = (style, ...of) => {
      const e = document.createElement("div");
      e.style.cssText = style;
      e.append(...of);
      return e;
    };
    const word = (text, style = "") => {
      const e = document.createElement("span");
      e.style.cssText = style;
      e.textContent = text;
      return e;
    };
    const [, name, address] = found.from.match(/^["'“”]*(.*?)["'“”]* ?(?:<|\[mailto:|\()+(?:mailto:)?([^<>()\[\]\s]+@[^<>()\[\]\s]+)/) ?? [, found.from, ""];
    const bare = (s) => s.toLowerCase().replace(/^(\s*[^\s:：]{1,6}\s*[:：])+/, "").replace(/\s+/g, " ").trim();
    const about = found.subject && bare(found.subject) !== bare(frame.dataset.subject ?? "") ? found.subject : "";
    const to = [found.to, found.cc].filter(Boolean).join(", ");
    const said = [found.date, to && frame.dataset.to.replace("{}", () => to)].filter(Boolean).join(" · ");
    const wraps = "all:initial;display:block;font:inherit;color:inherit;overflow-wrap:anywhere;";
    const head = make(
      `all:initial;display:flex;gap:4px 16px;padding:9px 14px 8px;border-bottom:1px solid ${line};background:${ground};color:${ink};font:${look.getPropertyValue("--size")}/1.4 ${look.getPropertyValue("--font")};cursor:default`,
      make(
        wraps + "flex:1;min-width:0",
        make(wraps, word(name.trim() || address, "font-weight:600"), word(name.trim() && address ? " " + address : "", `color:${quiet};font-size:.94em`)),
        ...(about ? [make(wraps, about)] : []),
        ...[said, ...found.more].map((s) => make(wraps + `color:${quiet}`, s)),
      ),
      word(frame.dataset.forwarded, `color:${quiet};font-size:.92em;white-space:nowrap;flex:none`),
    );
    const mail = make("display:block;padding:10px 14px 12px", inside);
    const whole = make(`display:block;margin:10px 0 2px;border:1px solid ${line}`, head, mail);
    whole.id = "mailroom-passed";
    range.insertNode(whole);

    // (No empty lines at its edges, and nothing left of what held it.)
    const blank = (n) => n && (n.nodeType === 8 || (n.nodeType === 3 && !n.data.trim()) || /^(BR|HR)$/.test(n.tagName) || (/^(P|DIV|SPAN|B|FONT|O:P|BLOCKQUOTE)$/.test(n.tagName) && !n.textContent.trim() && !n.querySelector("img, table, svg")));
    for (let e = mail; e.firstChild; ) {
      if (blank(e.firstChild)) e.firstChild.remove();
      else if (/^(DIV|P|BLOCKQUOTE)$/.test(e.firstChild.tagName)) e = e.firstChild;
      else break;
    }
    for (const [e, side] of [[mail.firstElementChild, "margin-top"], [mail.lastElementChild, "margin-bottom"]]) e?.style.setProperty(side, "0");
    if (holds) {
      const left = document.createRange();
      left.selectNodeContents(holds);
      left.setEndBefore(whole);
      if (!words(left)) holds.replaceWith(whole);
    }
    while (blank(whole.previousSibling)) whole.previousSibling.remove();
    return true;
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
      if (frame.dataset.passed !== "false" && passed.test(quote.textContent.trim().slice(0, 60))) return;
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
  if (!card()) fold();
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

/* Colophon runtime: the only script a page needs. Vanilla JS, no dependencies.
   Behaviour is attached to markup that is already complete and valid without it. */
(function () {
  "use strict";
  var doc = document;

  function all(sel, root) { return Array.prototype.slice.call((root || doc).querySelectorAll(sel)); }
  function pageEl() { return doc.querySelector(".cl-page") || doc.body; }

  // ------------------------------------------------------------------ actions

  function resolve(targets, self) {
    var out = [];
    (targets || []).forEach(function (t) {
      if (t === "this") { out.push(self); }
      else if (t[0] === "o") { var e = doc.getElementById(t[1]); if (e) { out.push(e); } }
      else if (t[0] === "t") { all('[data-tags~="' + String(t[1]).replace(/["\\]/g, "") + '"]').forEach(function (e) { out.push(e); }); }
    });
    return out;
  }

  function frames(fx, opacity) {
    var o = String(opacity);
    switch (fx) {
      case "fade": return [{ opacity: 0 }, { opacity: o }];
      case "zoom": return [{ opacity: 0, transform: "scale(.85)" }, { opacity: o, transform: "scale(1)" }];
      case "up": return [{ opacity: 0, transform: "translateY(40px)" }, { opacity: o, transform: "translateY(0)" }];
      case "down": return [{ opacity: 0, transform: "translateY(-40px)" }, { opacity: o, transform: "translateY(0)" }];
      case "left": return [{ opacity: 0, transform: "translateX(40px)" }, { opacity: o, transform: "translateX(0)" }];
      case "right": return [{ opacity: 0, transform: "translateX(-40px)" }, { opacity: o, transform: "translateX(0)" }];
    }
    return null;
  }

  function animate(el, fx, ms, reverse) {
    if (!fx || fx === "none" || !ms || !el.animate) { return null; }
    var k = frames(fx, window.getComputedStyle(el).opacity);
    if (!k) { return null; }
    if (reverse) { k.reverse(); }
    if (el._clAnim) { el._clAnim.cancel(); }
    el._clAnim = el.animate(k, { duration: ms, easing: "ease", fill: "none" });
    return el._clAnim;
  }

  function show(el, fx, ms) {
    el.classList.remove("cl-hide");
    animate(el, fx, ms, false);
  }

  function hide(el, fx, ms) {
    if (el.classList.contains("cl-hide")) { return; }
    var a = animate(el, fx, ms, true);
    if (a) { a.onfinish = function () { el.classList.add("cl-hide"); }; }
    else { el.classList.add("cl-hide"); }
  }

  function go(href) {
    var a = doc.createElement("a");
    a.setAttribute("href", href);
    a.style.display = "none";
    doc.body.appendChild(a);
    a.click();
    doc.body.removeChild(a);
  }

  function run(list, el, ev) {
    list.forEach(function (a) {
      switch (a.a) {
        case "show": resolve(a.t, el).forEach(function (t) { show(t, a.fx, a.ms); }); break;
        case "hide": resolve(a.t, el).forEach(function (t) { hide(t, a.fx, a.ms); }); break;
        case "toggle":
          resolve(a.t, el).forEach(function (t) {
            if (t.classList.contains("cl-hide")) { show(t, a.fx, a.ms); } else { hide(t, a.fx, a.ms); }
          });
          break;
        case "go": go(a.href); break;
        case "js":
          try { (new Function("el", "event", a.code)).call(el, el, ev); }
          catch (e) { if (window.console) { console.error("Colophon: script action failed:", e); } }
          break;
      }
    });
  }

  function wire() {
    all("[data-on-tap]").forEach(function (el) {
      var list = JSON.parse(el.getAttribute("data-on-tap"));
      el.addEventListener("click", function (ev) { run(list, el, ev); });
      el.addEventListener("keydown", function (ev) {
        if ((ev.key === "Enter" || ev.key === " ") && ev.target === el) { ev.preventDefault(); run(list, el, ev); }
      });
    });
    all("[data-on-load]").forEach(function (el) { run(JSON.parse(el.getAttribute("data-on-load")), el, null); });
  }

  // ------------------------------------------------------------------ lightbox

  function lightbox(src, alt) {
    var box = doc.createElement("div");
    box.className = "cl-lightbox";
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-label", "Enlarged image");
    var img = doc.createElement("img");
    img.setAttribute("src", src);
    img.setAttribute("alt", alt || "");
    var close = doc.createElement("button");
    close.className = "cl-lb-close";
    close.setAttribute("type", "button");
    close.setAttribute("aria-label", "Close");
    close.textContent = "\u00d7";
    function done() { box.parentNode && box.parentNode.removeChild(box); doc.removeEventListener("keydown", onKey); }
    function onKey(e) { if (e.key === "Escape") { done(); } }
    box.addEventListener("click", done);
    doc.addEventListener("keydown", onKey);
    box.appendChild(img);
    box.appendChild(close);
    pageEl().appendChild(box);
    close.focus();
  }

  // ------------------------------------------------------------------ gallery

  function gallery(root) {
    var slides = all(".cl-g-slide", root), thumbs = all(".cl-g-thumb", root), i = 0;
    if (!slides.length) { return; }
    function set(n) {
      i = (n + slides.length) % slides.length;
      slides.forEach(function (s, k) { s.classList.toggle("cl-on", k === i); });
      thumbs.forEach(function (t, k) { t.classList.toggle("cl-on", k === i); });
    }
    var prev = root.querySelector(".cl-g-prev"), next = root.querySelector(".cl-g-next");
    if (prev) { prev.addEventListener("click", function () { set(i - 1); }); }
    if (next) { next.addEventListener("click", function () { set(i + 1); }); }
    thumbs.forEach(function (t, k) { t.addEventListener("click", function () { set(k); }); });
    root.setAttribute("tabindex", "0");
    root.addEventListener("keydown", function (e) {
      if (e.key === "ArrowLeft") { set(i - 1); } else if (e.key === "ArrowRight") { set(i + 1); }
    });
    var stage = root.querySelector(".cl-g-stage"), x0 = null;
    stage.addEventListener("pointerdown", function (e) { x0 = e.clientX; });
    stage.addEventListener("pointerup", function (e) {
      if (x0 === null) { return; }
      var dx = e.clientX - x0; x0 = null;
      if (Math.abs(dx) > 50) { set(dx < 0 ? i + 1 : i - 1); }
    });
    if (root.getAttribute("data-full") === "1") {
      slides.forEach(function (s) {
        var img = s.querySelector("img");
        img.addEventListener("click", function () { lightbox(img.getAttribute("src"), img.getAttribute("alt")); });
      });
    }
  }

  // ------------------------------------------------------------------ quiz

  function quiz(root) {
    var paged = root.getAttribute("data-layout") === "paged";
    var showMissed = root.getAttribute("data-missed") === "1";
    var qs = all(".cl-q", root), cur = 0;
    var pos = root.querySelector(".cl-q-pos"), result = root.querySelector(".cl-q-result");
    var check = root.querySelector(".cl-q-check"), reset = root.querySelector(".cl-q-reset");

    function showQ(n) {
      cur = Math.max(0, Math.min(qs.length - 1, n));
      qs.forEach(function (q, k) { q.classList.toggle("cl-on", k === cur); });
      if (pos) { pos.textContent = (cur + 1) + " / " + qs.length; }
    }
    if (paged) {
      showQ(0);
      var p = root.querySelector(".cl-q-prev"), n = root.querySelector(".cl-q-next");
      if (p) { p.addEventListener("click", function () { showQ(cur - 1); }); }
      if (n) { n.addEventListener("click", function () { showQ(cur + 1); }); }
    }

    function doCheck() {
      var right = 0;
      qs.forEach(function (q) {
        var ok = true;
        all(".cl-a", q).forEach(function (a) {
          var input = a.querySelector("input"), picked = input.checked, correct = a.getAttribute("data-correct") === "1";
          a.classList.remove("cl-right", "cl-wrong", "cl-missed", "cl-show");
          if (picked && correct) { a.classList.add("cl-right", "cl-show"); }
          else if (picked) { a.classList.add("cl-wrong", "cl-show"); ok = false; }
          else if (correct) { ok = false; if (showMissed) { a.classList.add("cl-missed", "cl-show"); } }
          input.disabled = true;
        });
        if (ok) { right++; }
      });
      root.classList.add("cl-checked");
      if (check) { check.disabled = true; }
      result.textContent = right === qs.length ? "All correct!" : right + " of " + qs.length + " correct";
    }

    function doReset() {
      qs.forEach(function (q) {
        all(".cl-a", q).forEach(function (a) {
          a.classList.remove("cl-right", "cl-wrong", "cl-missed", "cl-show");
          var input = a.querySelector("input"); input.checked = false; input.disabled = false;
        });
      });
      root.classList.remove("cl-checked");
      if (check) { check.disabled = false; }
      result.textContent = "";
      if (paged) { showQ(0); }
    }

    if (check) { check.addEventListener("click", doCheck); }
    if (reset) { reset.addEventListener("click", doReset); }
  }

  // ------------------------------------------------------------------ pan & zoom

  function panzoom(root) {
    var img = root.querySelector("img");
    var max = parseFloat(root.getAttribute("data-max")) || 4;
    var canPan = root.getAttribute("data-pan") !== "0", canZoom = root.getAttribute("data-zoom") !== "0";
    var base = 1, s = 1, x = 0, y = 0, pointers = {}, lastDist = 0;

    function size() { return { W: root.clientWidth, H: root.clientHeight, w: img.naturalWidth, h: img.naturalHeight }; }
    function clamp() {
      var d = size(), sw = d.w * base * s, sh = d.h * base * s;
      x = sw <= d.W ? (d.W - sw) / 2 : Math.min(0, Math.max(d.W - sw, x));
      y = sh <= d.H ? (d.H - sh) / 2 : Math.min(0, Math.max(d.H - sh, y));
    }
    function apply() {
      var d = size();
      img.style.width = d.w + "px"; img.style.height = d.h + "px";
      img.style.transform = "translate(" + x + "px," + y + "px) scale(" + (base * s) + ")";
    }
    function fit() {
      var d = size();
      if (!d.w || !d.W) { return; }
      base = Math.min(d.W / d.w, d.H / d.h); s = 1; clamp(); apply();
    }
    function zoomAt(factor, cx, cy) {
      if (!canZoom) { return; }
      var ns = Math.max(1, Math.min(max, s * factor)), k = ns / s;
      x = cx - (cx - x) * k; y = cy - (cy - y) * k; s = ns; clamp(); apply();
    }
    function local(e) { var r = root.getBoundingClientRect(), sc = r.width / root.offsetWidth || 1; return { x: (e.clientX - r.left) / sc, y: (e.clientY - r.top) / sc }; }

    root.addEventListener("scroll", function () { root.scrollLeft = 0; root.scrollTop = 0; });
    root.addEventListener("wheel", function (e) {
      if (!canZoom) { return; }
      e.preventDefault(); var p = local(e); zoomAt(e.deltaY < 0 ? 1.15 : 1 / 1.15, p.x, p.y);
    }, { passive: false });
    root.addEventListener("pointerdown", function (e) {
      if (e.target.closest && e.target.closest(".cl-pz-ctl")) { return; }
      root.setPointerCapture && root.setPointerCapture(e.pointerId);
      pointers[e.pointerId] = local(e); root.classList.add("cl-dragging");
    });
    root.addEventListener("pointermove", function (e) {
      var prev = pointers[e.pointerId]; if (!prev) { return; }
      var now = local(e), ids = Object.keys(pointers);
      pointers[e.pointerId] = now;
      if (ids.length === 2 && canZoom) {
        var a = pointers[ids[0]], b = pointers[ids[1]], dist = Math.hypot(a.x - b.x, a.y - b.y);
        if (lastDist) { zoomAt(dist / lastDist, (a.x + b.x) / 2, (a.y + b.y) / 2); }
        lastDist = dist;
      } else if (ids.length === 1 && canPan) {
        x += now.x - prev.x; y += now.y - prev.y; clamp(); apply();
      }
    });
    function up(e) { delete pointers[e.pointerId]; lastDist = 0; if (!Object.keys(pointers).length) { root.classList.remove("cl-dragging"); } }
    root.addEventListener("pointerup", up);
    root.addEventListener("pointercancel", up);
    root.addEventListener("dblclick", function (e) { var p = local(e); if (s > 1) { fit(); } else { zoomAt(2, p.x, p.y); } });

    if (canZoom) {
      var ctl = doc.createElement("div"); ctl.className = "cl-pz-ctl";
      [["+", "Zoom in", function () { zoomAt(1.4, root.clientWidth / 2, root.clientHeight / 2); }],
       ["\u2212", "Zoom out", function () { zoomAt(1 / 1.4, root.clientWidth / 2, root.clientHeight / 2); }],
       ["\u21ba", "Reset view", fit]].forEach(function (d) {
        var b = doc.createElement("button"); b.setAttribute("type", "button"); b.setAttribute("aria-label", d[1]);
        b.textContent = d[0]; b.addEventListener("click", d[2]); ctl.appendChild(b);
      });
      root.appendChild(ctl);
    }
    if (img.complete) { fit(); } else { img.addEventListener("load", fit); }
    if (window.ResizeObserver) { new ResizeObserver(fit).observe(root); }
  }

  // ------------------------------------------------------------------ start

  function init() {
    wire();
    all(".cl-gallery").forEach(gallery);
    all(".cl-quiz").forEach(quiz);
    all(".cl-panzoom").forEach(panzoom);
    all(".cl-magnify").forEach(function (box) {
      var img = box.querySelector("img");
      box.addEventListener("click", function () { lightbox(img.getAttribute("src"), img.getAttribute("alt")); });
    });
  }

  window.colophon = {
    show: function (sel) { all(sel).forEach(function (e) { show(e); }); },
    hide: function (sel) { all(sel).forEach(function (e) { hide(e); }); },
    go: go
  };

  if (doc.readyState === "loading") { doc.addEventListener("DOMContentLoaded", init); } else { init(); }
})();

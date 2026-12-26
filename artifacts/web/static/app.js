"use strict";
(function () {
  const stored = (() => { try { return localStorage.getItem("theme"); } catch { return null; } })();
  if (stored) document.documentElement.dataset.theme = stored;
  if ("serviceWorker" in navigator) navigator.serviceWorker.register("/sw.js").catch(() => {});

  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
  let dirty = false;

  function setup() {
    const hash = location.hash.slice(1);
    $$("[data-from-hash]").forEach((i) => { if (hash) { i.value = hash; history.replaceState(null, "", location.pathname); } });
    togglePayment();
    suggest();
    if ($("[data-autorefresh]")) setTimeout(() => location.reload(), 1500);
  }
  function togglePayment() {
    $$("[data-when]").forEach((box) => {
      const sel = box.closest("form").querySelector("[data-payment]");
      box.hidden = !sel || sel.value !== box.dataset.when;
    });
  }
  async function suggest() {
    const out = $("[data-suggestion]"), card = $("[data-card]");
    if (!out || !card || !card.value) { if (out) out.textContent = ""; return; }
    const date = card.form.elements.date.value;
    try {
      const r = await fetch(`/cards/suggest?card=${encodeURIComponent(card.value)}&date=${encodeURIComponent(date)}`);
      if (!r.ok) throw new Error();
      const j = await r.json();
      out.textContent = `Primeira fatura sugerida: ${j.label}. Altere o mês acima se precisar.`;
    } catch { out.textContent = "Não foi possível sugerir a fatura agora."; }
  }
  function network() { const o = $("#offline"); if (o) o.hidden = navigator.onLine; }

  document.addEventListener("click", (e) => {
    const t = e.target.closest("button");
    if (!t) return;
    if (t.matches("[data-theme-toggle]")) {
      const dark = document.documentElement.dataset.theme ? document.documentElement.dataset.theme === "dark" : matchMedia("(prefers-color-scheme: dark)").matches;
      const next = dark ? "light" : "dark";
      document.documentElement.dataset.theme = next;
      try { localStorage.setItem("theme", next); } catch {}
    }
    if (t.matches("[data-back]")) history.length > 1 ? history.back() : location.assign("/dashboard");
    if (t.matches("[data-reload]")) location.reload();
    if (t.matches("[data-category]")) {
      t.closest("form").elements.category.value = t.dataset.category;
      $$("[data-category]").forEach((b) => b.setAttribute("aria-pressed", String(b === t)));
    }
  });
  document.addEventListener("input", (e) => { if (e.target.closest('form[method="post"]')) dirty = true; });
  document.addEventListener("change", (e) => {
    if (e.target.matches("[data-autosubmit]")) e.target.form.requestSubmit();
    if (e.target.matches("[data-payment]")) togglePayment();
    if (e.target.matches("[data-card]") || e.target.name === "date") suggest();
  });
  document.addEventListener("submit", (e) => {
    const f = e.target;
    if (f.method !== "post") return;
    if (!navigator.onLine) { e.preventDefault(); network(); alert("Sem conexão: nada foi gravado. Tente novamente quando a rede voltar."); return; }
    if (f.dataset.confirm && !confirm(f.dataset.confirm)) { e.preventDefault(); return; }
    if (f.dataset.sent) { e.preventDefault(); return; }
    f.dataset.sent = "1";
    $$("button[type=submit]", f).forEach((b) => (b.disabled = true));
    const l = $("#loading"); if (l) l.hidden = false;
  });
  // Simulador: envia o arquivo de áudio como corpo da requisição.
  document.addEventListener("submit", async (e) => {
    const f = e.target;
    if (!f.matches("[data-audio-upload]")) return;
    e.preventDefault();
    const file = f.elements.file.files[0], status = $("[data-audio-status]", f), button = $("button", f);
    if (!file) return;
    if (file.size > Number(f.dataset.max)) { status.textContent = "Arquivo grande demais."; return; }
    button.disabled = true;
    status.textContent = "Enviando…";
    try {
      const r = await fetch(`/dev/simulator/audio?phone=${encodeURIComponent(f.dataset.phone)}`, {
        method: "POST", headers: { "x-csrf-token": f.elements._csrf.value, "content-type": "application/octet-stream" }, body: file, redirect: "manual",
      });
      if (r.status !== 204) throw new Error();
      location.assign(`/dev/simulator?phone=${encodeURIComponent(f.dataset.phone)}`);
    } catch {
      button.disabled = false;
      status.textContent = "Não foi possível enviar. Recarregue a página e tente de novo.";
    }
  });
  window.addEventListener("pageshow", (e) => {
    if (!e.persisted) return;
    $$("form[data-sent]").forEach((f) => { delete f.dataset.sent; $$("button", f).forEach((b) => (b.disabled = false)); });
    const l = $("#loading"); if (l) l.hidden = true;
  });
  window.addEventListener("online", network);
  window.addEventListener("offline", network);

  // Atualização entre sessões: consulta a versão da casa a cada 3 s sem descartar formulários em uso.
  async function poll() {
    const body = document.body;
    if (!body.dataset.version || document.hidden || !navigator.onLine) return;
    try {
      const r = await fetch("/live/version", { headers: { accept: "application/json" }, redirect: "manual" });
      if (!r.ok) return;
      const { version } = await r.json();
      if (String(version) === body.dataset.version) return;
      const busy = dirty || document.activeElement?.closest?.("#content form") || $("#content details[open] form[method=post]") || location.pathname.startsWith("/transactions/new") || location.pathname.startsWith("/dev/") || $("[data-testid]");
      if (busy) { $("#updates").hidden = false; return; }
      const page = await fetch(location.href);
      if (!page.ok) return;
      const doc = new DOMParser().parseFromString(await page.text(), "text/html");
      $("#content").replaceWith(doc.getElementById("content"));
      body.dataset.version = doc.body.dataset.version;
      setup();
    } catch { /* tenta de novo no próximo ciclo */ }
  }
  document.addEventListener("DOMContentLoaded", () => { network(); setup(); setInterval(poll, 3000); });
})();

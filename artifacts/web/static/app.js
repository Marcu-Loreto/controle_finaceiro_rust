"use strict";
(function () {
  const stored = (() => { try { return localStorage.getItem("theme"); } catch { return null; } })();
  if (stored) document.documentElement.dataset.theme = stored;

  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
  let dirty = false;

  // Valores em reais: os dois últimos dígitos digitados são os centavos. Só texto e inteiros.
  const MAX_CENTS = 100000000000;
  const money = (sign, digits) => {
    const d = digits.replace(/^0+(?=\d)/, "").padStart(3, "0");
    return `${sign}R$ ${d.slice(0, -2).replace(/\B(?=(\d{3})+(?!\d))/g, ".")},${d.slice(-2)}`;
  };
  // Valor pronto (colado ou vindo do servidor) é sempre lido em reais: "150" = R$ 150,00.
  function readReais(text, signed) {
    let s = text.replace(/\s/g, ""), sign = "";
    if (signed && s.startsWith("-")) { sign = "-"; s = s.slice(1); }
    s = s.replace(/^r\$/i, "");
    const m = /^(\d{1,3}(?:\.\d{3})+|\d+)(?:,(\d{1,2}))?$/.exec(s) || /^(\d+)\.(\d{1,2})$/.exec(s);
    return m ? money(sign, m[1].replace(/\./g, "") + (m[2] || "").padEnd(2, "0")) : null;
  }
  const digitsOf = (v) => v.replace(/\D/g, "");
  function keep(i) {
    i.dataset.prev = i.value;
    i.setCustomValidity(Number(digitsOf(i.value)) > MAX_CENTS ? "O valor máximo é R$ 1.000.000.000,00." : "");
  }
  function takeReady(i, text) {
    const value = readReais(text.trim(), i.hasAttribute("data-signed"));
    if (value === null) {
      i.value = i.dataset.prev || "";
      i.setCustomValidity("Não entendi este valor. Use, por exemplo, 1.250,90.");
      i.reportValidity();
      return;
    }
    i.value = value;
    keep(i);
  }
  function typed(i, inputType) {
    let fromEnd = i.value.length - i.selectionEnd;
    const sign = i.hasAttribute("data-signed") && i.value.startsWith("-") ? "-" : "";
    let digits = digitsOf(i.value).slice(0, 15);
    // Apagar só o ponto ou a vírgula apaga o dígito anterior, para o cursor não travar.
    if (inputType === "deleteContentBackward" && digits === digitsOf(i.dataset.prev || "")) {
      const before = digitsOf(i.value.slice(0, i.selectionEnd)).length;
      if (before) digits = digits.slice(0, before - 1) + digits.slice(before);
    }
    const emptied = inputType.startsWith("delete") && /^0*$/.test(digits);
    i.value = !digits || emptied ? sign : money(sign, digits);
    fromEnd = Math.min(fromEnd, i.value.length);
    i.setSelectionRange(i.value.length - fromEnd, i.value.length - fromEnd);
    keep(i);
  }
  function setupMoney() {
    $$("input[data-money]").forEach((i) => {
      // O teclado só numérico é seguro apenas com a máscara ativa; sem ela o HTML mantém "decimal".
      i.inputMode = "numeric";
      if (!i.placeholder || i.placeholder === "0,00") i.placeholder = "R$ 0,00";
      const value = i.value && readReais(i.value, i.hasAttribute("data-signed"));
      if (value) i.value = value;
      keep(i);
    });
  }
  const isMoney = (el) => el instanceof HTMLInputElement && el.hasAttribute("data-money") && !el.readOnly;
  document.addEventListener("paste", (e) => {
    if (!isMoney(e.target)) return;
    e.preventDefault();
    takeReady(e.target, e.clipboardData.getData("text"));
    dirty = true;
  });
  document.addEventListener("input", (e) => {
    if (!isMoney(e.target)) return;
    const type = e.inputType || "insertReplacementText";
    const data = e.data ?? (type === "insertReplacementText" ? e.target.value : "");
    // Sugestão da área de transferência do teclado chega como texto pronto, sem evento "paste".
    if (type.startsWith("insert") && data.length > 1 && /[.,$]/.test(data)) takeReady(e.target, data);
    else typed(e.target, type);
  });
  // Toque no campo leva o cursor ao fim, para os dígitos entrarem pelos centavos.
  const toEnd = (e) => {
    const i = e.target;
    if (isMoney(i) && i.selectionStart === i.selectionEnd) i.setSelectionRange(i.value.length, i.value.length);
  };
  document.addEventListener("focusin", (e) => setTimeout(() => toEnd(e)));
  document.addEventListener("click", toEnd);

  function setup() {
    setupMoney();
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
  const OFFLINE = "Sem conexão. Nada será gravado até a rede voltar.";
  const STALE = "Sem contato com o servidor. Os valores na tela podem estar desatualizados.";
  function network(reachable = true) {
    const o = $("#offline");
    if (!o) return;
    o.textContent = navigator.onLine ? STALE : OFFLINE;
    o.hidden = navigator.onLine && reachable;
  }

  // Versão nova do app: avisa e só troca quando a pessoa pedir.
  let updating = false;
  function offerUpdate(worker) {
    if ($("#app-update")) return;
    const bar = document.createElement("div");
    bar.id = "app-update"; bar.className = "banner info"; bar.setAttribute("role", "status");
    const button = document.createElement("button");
    button.type = "button"; button.textContent = "Atualizar";
    button.addEventListener("click", () => {
      if (dirty && !confirm("Atualizar agora descarta o que você digitou. Continuar?")) return;
      updating = true; worker.postMessage("skip-waiting");
    });
    bar.append("Há uma versão nova do aplicativo. ", button);
    document.body.prepend(bar);
  }
  async function serviceWorker() {
    if (!("serviceWorker" in navigator)) return;
    navigator.serviceWorker.addEventListener("controllerchange", () => { if (updating) location.reload(); });
    try {
      const reg = await navigator.serviceWorker.register("/sw.js", { updateViaCache: "none" });
      if (reg.waiting && navigator.serviceWorker.controller) offerUpdate(reg.waiting);
      reg.addEventListener("updatefound", () => {
        const next = reg.installing;
        next.addEventListener("statechange", () => {
          if (next.state === "installed" && navigator.serviceWorker.controller) offerUpdate(next);
        });
      });
      document.addEventListener("visibilitychange", () => { if (!document.hidden) reg.update().catch(() => {}); });
    } catch { /* sem service worker o site continua funcionando */ }
  }

  // Botão "Instalar" só aparece quando o navegador oferece a instalação (Android e desktop).
  let installPrompt = null;
  const installed = () => matchMedia("(display-mode: standalone)").matches || navigator.standalone === true;
  function showInstall() {
    const b = $("[data-install]"), done = $("[data-installed]");
    if (b) b.hidden = !installPrompt || installed();
    if (done) done.hidden = !installed();
  }
  window.addEventListener("beforeinstallprompt", (e) => { e.preventDefault(); installPrompt = e; showInstall(); });
  window.addEventListener("appinstalled", () => { installPrompt = null; showInstall(); });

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
    if (t.matches("[data-install]") && installPrompt) { installPrompt.prompt(); installPrompt = null; showInstall(); }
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
  window.addEventListener("online", () => network());
  window.addEventListener("offline", () => network());

  // Atualização entre sessões: consulta a versão da casa a cada 3 s sem descartar formulários em uso.
  async function poll() {
    const body = document.body;
    if (!body.dataset.version || document.hidden || !navigator.onLine) return;
    try {
      const r = await fetch("/live/version", { headers: { accept: "application/json" }, redirect: "manual" });
      network(r.status < 500);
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
    } catch { network(false); /* tenta de novo no próximo ciclo */ }
  }
  document.addEventListener("DOMContentLoaded", () => { network(); setup(); showInstall(); serviceWorker(); setInterval(poll, 3000); });
})();

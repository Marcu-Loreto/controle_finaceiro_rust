// Auditoria de acessibilidade (axe-core, WCAG 2.2 AA) e medição de desempenho no Chromium.
// Uso: npm i --prefix /tmp/a11y axe-core && AXE=/tmp/a11y/node_modules/axe-core/axe.min.js E2E_SCRIPT=e2e/audit.mjs bash scripts/e2e.sh
import { chromium } from "playwright-core";
import { execSync } from "node:child_process";
import { readFile } from "node:fs/promises";

const BASE = process.env.BASE;
const axe = await readFile(process.env.AXE, "utf8");
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM ?? execSync("command -v chromium").toString().trim(), args: ["--no-sandbox"] });
// bypassCSP: necessário só para injetar o axe; a CSP do app não muda.
const context = await browser.newContext({ viewport: { width: 360, height: 740 }, locale: "pt-BR", bypassCSP: true, reducedMotion: "reduce" });
const page = await context.newPage();
const submit = (name) => Promise.all([page.waitForNavigation(), page.getByRole("button", { name, exact: true }).click()]);
let violations = 0, passes = 0;

async function audit(path) {
  await page.goto(BASE + path);
  await page.evaluate(() => document.querySelectorAll("details").forEach((d) => (d.open = true)));
  await page.addScriptTag({ content: axe });
  for (const theme of ["light", "dark"]) {
    await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
    const result = await page.evaluate(() => window.axe.run(document, { runOnly: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] }));
    passes += result.passes.length;
    for (const v of result.violations) {
      violations++;
      console.log(`FALHA ${path} (${theme}) ${v.id}: ${v.nodes.slice(0, 3).map((n) => n.target.join(" ")).join(" | ")}`);
    }
  }
}

try {
  for (const path of ["/login", "/register", "/forgot", "/static/offline.html", "/static/unconfirmed.html"]) await audit(path);
  await page.goto(`${BASE}/register`);
  await page.getByLabel("Seu nome").fill("Marina");
  await page.getByLabel("E-mail").fill(`audit-${Date.now()}@exemplo.test`);
  await page.getByLabel("Senha").fill("senha-bem-longa-123");
  await submit("Criar conta");
  await audit("/households");
  await page.getByLabel("Nome da casa").fill("Casa da Marina");
  await submit("Criar casa");
  for (const [kind, value, category] of [["income", "5000", "salário"], ["expense", "120,50", "supermercado"]]) {
    await page.goto(`${BASE}/transactions/new?kind=${kind}`);
    await page.getByLabel("Valor (R$)").fill(value);
    await page.getByRole("button", { name: category }).click();
    await submit("Salvar");
  }
  await page.locator(".items a").first().click();
  await audit(new URL(page.url()).pathname);
  for (const path of ["/dashboard", "/transactions", "/transactions/new", "/transactions/new?kind=transfer", "/reports", "/budget", "/cards", "/goals", "/settings", "/more", "/account"]) await audit(path);
  console.log(`\nAcessibilidade: ${violations} violação(ões) automáticas, ${passes} verificações aprovadas.`);

  // Desempenho: CPU 4x mais lenta e rede de 1,6 Mbit/s com 150 ms (aproximação de celular modesto).
  // Sem service worker: as buscas dele escapariam da limitação de rede.
  const slow = await browser.newContext({ viewport: { width: 360, height: 740 }, serviceWorkers: "block" });
  await slow.addCookies(await context.cookies());
  const lab = await slow.newPage();
  const cdp = await slow.newCDPSession(lab);
  await cdp.send("Network.enable");
  await cdp.send("Network.setCacheDisabled", { cacheDisabled: true });
  await cdp.send("Network.emulateNetworkConditions", { offline: false, latency: 150, downloadThroughput: 200000, uploadThroughput: 93750 });
  await cdp.send("Emulation.setCPUThrottlingRate", { rate: 4 });
  await slow.addInitScript(() => {
    window.__m = { lcp: 0, cls: 0, inp: 0 };
    new PerformanceObserver((l) => { for (const e of l.getEntries()) window.__m.lcp = e.startTime; }).observe({ type: "largest-contentful-paint", buffered: true });
    new PerformanceObserver((l) => { for (const e of l.getEntries()) if (!e.hadRecentInput) window.__m.cls += e.value; }).observe({ type: "layout-shift", buffered: true });
    new PerformanceObserver((l) => { for (const e of l.getEntries()) window.__m.inp = Math.max(window.__m.inp, e.duration); }).observe({ type: "event", durationThreshold: 16, buffered: true });
  });
  for (const [path, click] of [["/dashboard", "Alternar tema claro ou escuro"], ["/transactions", "Alternar tema claro ou escuro"], ["/transactions/new", "supermercado"], ["/reports", "Alternar tema claro ou escuro"]]) {
    const runs = [];
    for (let i = 0; i < 3; i++) {
      await lab.goto(BASE + path, { waitUntil: "load" });
      await lab.waitForTimeout(600);
      await lab.getByRole("button", { name: click }).click();
      await lab.waitForTimeout(400);
      runs.push(await lab.evaluate(() => window.__m));
    }
    const median = (k) => runs.map((r) => r[k]).sort((a, b) => a - b)[1];
    console.log(`${path}: LCP ${Math.round(median("lcp"))} ms · CLS ${median("cls").toFixed(3)} · interação ${Math.round(median("inp"))} ms`);
  }
  if (violations) process.exitCode = 1;
} finally {
  await browser.close();
}

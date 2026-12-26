import { chromium } from "playwright-core";
import assert from "node:assert/strict";
import { execSync } from "node:child_process";
import { readFile } from "node:fs/promises";

const BASE = process.env.BASE;
const SHOTS = process.env.SHOTS ?? "/tmp/casa-shots";
const executablePath = process.env.CHROMIUM ?? execSync("command -v chromium").toString().trim();
const browser = await chromium.launch({ executablePath, args: ["--no-sandbox"] });
const results = [];
const step = async (name, fn) => { await fn(); results.push(name); console.log("OK  " + name); };
const errors = [];

async function session(width, height) {
  const context = await browser.newContext({ viewport: { width, height }, locale: "pt-BR", acceptDownloads: true });
  const page = await context.newPage();
  page.on("pageerror", (e) => errors.push(e.message));
  page.on("console", (m) => { if (m.type() === "error" && !/ERR_INTERNET_DISCONNECTED|status of 4\d\d/.test(m.text())) errors.push(m.text()); });
  page.on("dialog", (d) => d.accept());
  return { context, page };
}
const noOverflow = async (page, label) => {
  const extra = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
  assert.ok(extra <= 0, `${label}: rolagem horizontal de ${extra}px`);
};
const submit = (page, name) => Promise.all([page.waitForNavigation(), page.getByRole("button", { name, exact: true }).click()]);

const phone = await session(360, 740);
const page = phone.page;
const email = `e2e-${Date.now()}@exemplo.test`;
try {
  await step("cadastro, login e criação da casa (360 px)", async () => {
    await page.goto(`${BASE}/dashboard`);
    await page.getByRole("link", { name: "Criar conta" }).click();
    await page.getByLabel("Seu nome").fill("Marina");
    await page.getByLabel("E-mail").fill(email);
    await page.getByLabel("Senha").fill("senha-bem-longa-123");
    await submit(page, "Criar conta");
    await page.getByLabel("Nome da casa").fill("Casa da Marina");
    await submit(page, "Criar casa");
    await page.getByText("Nada registrado neste mês").waitFor();
    await page.screenshot({ path: `${SHOTS}/vazio-360.png` });
  });

  const desktop = await session(1440, 900);
  await step("segunda sessão: login em 1440 px", async () => {
    await desktop.page.goto(`${BASE}/login`);
    await desktop.page.getByLabel("E-mail").fill(email);
    await desktop.page.getByLabel("Senha").fill("senha-bem-longa-123");
    await submit(desktop.page, "Entrar");
    await desktop.page.getByRole("heading", { name: /Saldo projetado/ }).waitFor();
  });

  await step("lançamento rápido de receita e despesa", async () => {
    await page.goto(`${BASE}/transactions/new?kind=income`);
    await page.getByLabel("Valor (R$)").fill("15.000,00");
    await page.getByRole("button", { name: "salário" }).click();
    await submit(page, "Salvar");
    await page.getByRole("link", { name: "Novo lançamento" }).click();
    await page.getByLabel("Valor (R$)").fill("7000");
    await page.getByRole("button", { name: "supermercado" }).click();
    await submit(page, "Salvar");
    await page.getByText("Salvo com sucesso.").waitFor();
  });

  await step("a outra sessão atualiza em até 5 s", async () => {
    await desktop.page.getByText("R$ 8.000,00").first().waitFor({ timeout: 5000 });
  });

  await step("formulário aberto não é perdido quando há atualização", async () => {
    await desktop.page.goto(`${BASE}/transactions/new`);
    await desktop.page.getByLabel("Valor (R$)").fill("123,45");
    await page.goto(`${BASE}/transactions/new`);
    await page.getByLabel("Valor (R$)").fill("500");
    await page.getByRole("button", { name: "gasolina" }).click();
    await page.getByLabel("Situação").selectOption("planned");
    await submit(page, "Salvar");
    await desktop.page.getByText("Há atualizações de outra sessão.").waitFor({ timeout: 6000 });
    assert.equal(await desktop.page.getByLabel("Valor (R$)").inputValue(), "123,45");
  });

  await step("painel no celular e no desktop sem rolagem horizontal", async () => {
    await page.goto(`${BASE}/dashboard`);
    await page.getByText("46,67%").waitFor();
    await noOverflow(page, "painel 360");
    await page.screenshot({ path: `${SHOTS}/painel-360.png`, fullPage: true });
    await desktop.page.goto(`${BASE}/dashboard`);
    await noOverflow(desktop.page, "painel 1440");
    await desktop.page.screenshot({ path: `${SHOTS}/painel-1440.png` });
    for (const path of ["/transactions", "/transactions/new", "/reports", "/budget", "/cards", "/goals", "/settings", "/more"]) {
      await page.goto(BASE + path);
      await noOverflow(page, `${path} 360`);
    }
  });

  await step("categoria do painel abre o extrato filtrado", async () => {
    await page.goto(`${BASE}/dashboard`);
    await page.locator("a.cat", { hasText: "supermercado" }).click();
    await page.getByRole("heading", { name: "Lançamentos" }).waitFor();
    assert.equal(await page.locator(".items li").count(), 1);
  });

  await step("filtros de relatório e exportação CSV/XLSX", async () => {
    await page.goto(`${BASE}/reports`);
    await page.getByLabel("Situação").selectOption("planned");
    await submit(page, "Gerar relatório");
    assert.equal(await page.locator(".items li").count(), 1);
    for (const [name, check] of [["Exportar CSV", (b) => b.toString("utf8").includes("gasolina")], ["Exportar XLSX", (b) => b.subarray(0, 2).toString() === "PK"]]) {
      const [download] = await Promise.all([page.waitForEvent("download"), page.getByRole("link", { name }).click()]);
      assert.ok(check(await readFile(await download.path())), name);
    }
  });

  await step("tema escuro e foco por teclado", async () => {
    await page.goto(`${BASE}/dashboard`);
    const before = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
    await page.getByRole("button", { name: /tema/i }).click();
    assert.notEqual(await page.evaluate(() => getComputedStyle(document.body).backgroundColor), before);
    await page.screenshot({ path: `${SHOTS}/escuro-360.png` });
    await page.getByRole("button", { name: /tema/i }).click();
    await page.keyboard.press("Tab");
    assert.ok(await page.evaluate(() => document.activeElement !== document.body));
  });

  await step("sem rede: avisa e não simula gravação", async () => {
    await page.goto(`${BASE}/transactions/new`);
    await page.getByLabel("Valor (R$)").fill("9");
    await page.getByRole("button", { name: "lanche" }).click();
    await phone.context.setOffline(true);
    await page.getByRole("button", { name: "Salvar" }).click();
    await page.getByText("Sem conexão. Nada será gravado").waitFor();
    assert.equal(await page.getByLabel("Valor (R$)").inputValue(), "9");
    await phone.context.setOffline(false);
    await page.goto(`${BASE}/transactions`);
    assert.equal(await page.getByText("-R$ 9,00").count(), 0);
  });

  await step("lançamento completo em 1440 px e pagamento parcial em 360 px", async () => {
    await desktop.page.goto(`${BASE}/transactions/new`);
    await desktop.page.getByLabel("Valor (R$)").fill("100");
    await desktop.page.getByRole("button", { name: "luz" }).click();
    await desktop.page.getByLabel("Situação").selectOption("planned");
    await noOverflow(desktop.page, "formulário 1440");
    await submit(desktop.page, "Salvar");
    await noOverflow(desktop.page, "depois de salvar 1440");
    await page.goto(`${BASE}/expenses`);
    await page.locator(".items a", { hasText: "Luz" }).click();
    await page.getByText("Pagar só uma parte").click();
    await page.getByLabel("Valor da parte (R$)").fill("40");
    await noOverflow(page, "pagamento parcial 360");
    await submit(page, "Registrar parte");
    await page.getByText("saldo restante").first().waitFor();
    await page.getByText("-R$ 60,00").first().waitFor();
  });

  await step("vínculo e conversa pelo simulador", async () => {
    await page.goto(`${BASE}/settings`);
    await page.getByLabel("Telefone com DDD").fill("11 99999-0000");
    await submit(page, "Vincular número");
    const code = (await page.getByTestId("phone-code").innerText()).trim();
    await page.goto(`${BASE}/dev/simulator`);
    const send = async (text, expect) => {
      await page.getByLabel("Mensagem").fill(text);
      await submit(page, "Enviar");
      await page.locator(".chat pre", { hasText: expect }).last().waitFor({ timeout: 10000 });
    };
    await send(code, "vinculado");
    await send("Gastei 250 reais de gasolina no Pix", "Confira antes de salvar");
    await send("1", "Salvo.");
    if (process.env.WHISPER_BIN) {
      await page.getByLabel(/Arquivo de áudio/).setInputFiles("tests/fixtures/gasto_ptbr.ogg");
      await page.getByRole("button", { name: "Enviar áudio" }).click();
      await page.locator(".chat pre", { hasText: "Transcrição do Whisper" }).waitFor({ timeout: 90000 });
    }
    await noOverflow(page, "simulador 360");
    await page.screenshot({ path: `${SHOTS}/conversa-360.png`, fullPage: true });
  });

  await step("sem erros de JavaScript", async () => assert.deepEqual(errors, []));
  console.log(`\n${results.length} cenários de navegador aprovados.`);
} catch (error) {
  await page.screenshot({ path: `${SHOTS}/falha.png`, fullPage: true }).catch(() => {});
  console.error(error);
  process.exitCode = 1;
} finally {
  await browser.close();
}

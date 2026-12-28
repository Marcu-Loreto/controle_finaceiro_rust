import { chromium } from "playwright-core";
import assert from "node:assert/strict";
import { execSync } from "node:child_process";
import { appendFile, readFile } from "node:fs/promises";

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
  page.on("console", (m) => { if (m.type() === "error" && !/ERR_INTERNET_DISCONNECTED|ERR_FAILED|status of 4\d\d/.test(m.text())) errors.push(m.text()); });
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
    await page.getByLabel("Valor (R$)").fill("7000,00");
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
    await page.getByLabel("Valor (R$)").fill("500,00");
    await page.getByRole("button", { name: "gasolina" }).click();
    await page.getByLabel("Situação").selectOption("planned");
    await submit(page, "Salvar");
    await desktop.page.getByText("Há atualizações de outra sessão.").waitFor({ timeout: 6000 });
    assert.equal(await desktop.page.getByLabel("Valor (R$)").inputValue(), "R$ 123,45");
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
    await page.getByLabel("Valor (R$)").fill("9,00");
    await page.getByRole("button", { name: "lanche" }).click();
    await phone.context.setOffline(true);
    await page.getByRole("button", { name: "Salvar" }).click();
    await page.getByText("Sem conexão. Nada será gravado").waitFor();
    assert.equal(await page.getByLabel("Valor (R$)").inputValue(), "R$ 9,00");
    await phone.context.setOffline(false);
    await page.goto(`${BASE}/transactions`);
    assert.equal(await page.getByText("-R$ 9,00").count(), 0);
  });

  await step("lançamento completo em 1440 px e pagamento parcial em 360 px", async () => {
    await desktop.page.goto(`${BASE}/transactions/new`);
    await desktop.page.getByLabel("Valor (R$)").fill("100,00");
    await desktop.page.getByRole("button", { name: "luz" }).click();
    await desktop.page.getByLabel("Situação").selectOption("planned");
    await noOverflow(desktop.page, "formulário 1440");
    await submit(desktop.page, "Salvar");
    await noOverflow(desktop.page, "depois de salvar 1440");
    await page.goto(`${BASE}/expenses`);
    await page.locator(".items a", { hasText: "Luz" }).click();
    await page.getByText("Pagar só uma parte").click();
    await page.getByLabel("Valor da parte (R$)").fill("40,00");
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

  await step("PWA: manifesto instalável e service worker no controle", async () => {
    await page.goto(`${BASE}/dashboard`);
    await page.evaluate(() => navigator.serviceWorker.ready);
    await page.reload();
    assert.ok(await page.evaluate(() => Boolean(navigator.serviceWorker.controller)));
    const cdp = await phone.context.newCDPSession(page);
    const manifest = await cdp.send("Page.getAppManifest");
    assert.deepEqual(manifest.errors, []);
    const { installabilityErrors } = await cdp.send("Page.getInstallabilityErrors");
    assert.deepEqual(installabilityErrors.filter((e) => e.errorId !== "in-incognito"), []);
    await page.goto(`${BASE}/more`);
    await page.getByText("Instalar no celular").click();
    await page.getByText("Adicionar à Tela de Início").waitFor();
    await noOverflow(page, "instalação 360");
  });

  const cached = () => page.evaluate(async () => {
    const out = [];
    for (const name of await caches.keys()) for (const r of await (await caches.open(name)).keys()) out.push(new URL(r.url).pathname);
    return out.sort();
  });
  await step("PWA: o cache guarda somente arquivos públicos", async () => {
    for (const path of ["/dashboard", "/transactions", "/reports", "/settings"]) await page.goto(BASE + path);
    const list = await cached();
    assert.ok(list.length > 0);
    assert.ok(list.every((p) => p.startsWith("/static/")), list.join(", "));
  });

  await step("PWA: sem rede, abre a tela genérica e não confirma envios", async () => {
    await page.goto(`${BASE}/transactions/new`);
    await page.getByLabel("Valor (R$)").fill("8,00");
    await page.getByRole("button", { name: "lanche" }).click();
    await phone.context.setOffline(true);
    // form.submit() ignora o bloqueio do app.js, como uma queda no meio do envio.
    await Promise.all([page.waitForNavigation(), page.evaluate(() => document.querySelector("form.entry").submit())]);
    await page.getByRole("heading", { name: "Não foi possível confirmar o envio" }).waitFor();
    await page.goto(`${BASE}/dashboard`);
    await page.getByRole("heading", { name: "Sem conexão" }).waitFor();
    assert.equal(await page.getByText("R$").count(), 0);
    await noOverflow(page, "sem conexão 360");
    await phone.context.setOffline(false);
    await Promise.all([page.waitForNavigation(), page.getByRole("button", { name: "Tentar novamente" }).click()]);
    await page.getByRole("heading", { name: /Saldo projetado/ }).waitFor();
  });

  await step("PWA: versão nova espera o toque em Atualizar e apaga o cache antigo", async () => {
    const before = await page.evaluate(() => caches.keys());
    await appendFile(`${process.env.STATIC_DIR}/app.css`, "\n/* versão nova */\n");
    await page.evaluate(async () => (await navigator.serviceWorker.ready).update());
    await page.getByText("Há uma versão nova do aplicativo.").waitFor({ timeout: 10000 });
    assert.equal((await page.evaluate(() => caches.keys())).length, 2);
    await Promise.all([page.waitForNavigation(), page.getByRole("button", { name: "Atualizar", exact: true }).click()]);
    await page.waitForFunction(async (old) => { const k = await caches.keys(); return k.length === 1 && k[0] !== old; }, before[0]);
  });

  const sql = (q) => execSync("psql \"$DATABASE_URL\" -tAc \"$Q\"", { env: { ...process.env, Q: q } }).toString().trim();
  const stored = (name) => sql(`SELECT string_agg(amount_cents::text, ',') FROM transactions WHERE description='${name}' AND deleted_at IS NULL`);

  await step("máscara de valor: digitar, apagar, colar e limite", async () => {
    await page.goto(`${BASE}/transactions/new`);
    const field = page.getByLabel("Valor (R$)");
    assert.equal(await field.getAttribute("inputmode"), "numeric");
    for (const [typed, shown] of [["1", "0,01"], ["12", "0,12"], ["125", "1,25"], ["1253", "12,53"], ["12532", "125,32"], ["15000", "150,00"], ["125090", "1.250,90"]]) {
      await field.fill("");
      await field.pressSequentially(typed);
      assert.equal(await field.inputValue(), `R$ ${shown}`, typed);
    }
    await field.press("Backspace");
    assert.equal(await field.inputValue(), "R$ 125,09");
    for (let i = 0; i < 5; i++) await field.press("Backspace");
    assert.equal(await field.inputValue(), "", "apagar tudo deixa o campo vazio");
    const paste = (text) => field.evaluate((el, text) => {
      const data = new DataTransfer();
      data.setData("text", text);
      el.dispatchEvent(new ClipboardEvent("paste", { clipboardData: data, bubbles: true, cancelable: true }));
    }, text);
    for (const [text, shown] of [["125,32", "125,32"], ["R$ 125,32", "125,32"], ["1.250,90", "1.250,90"], ["R$ 1.250,90", "1.250,90"], ["150", "150,00"], ["125.32", "125,32"]]) {
      await paste(text);
      assert.equal(await field.inputValue(), `R$ ${shown}`, text);
    }
    await paste("1,250.90");
    assert.equal(await field.inputValue(), "R$ 125,32", "valor ambíguo é recusado");
    assert.equal(await field.evaluate((el) => el.checkValidity()), false);
    await field.fill("");
    await field.pressSequentially("100000000001");
    assert.equal(await field.evaluate((el) => el.checkValidity()), false, "acima do limite");
  });

  await step("caso relatado: digitar, corrigir pela fatura e excluir com confirmação (360 px)", async () => {
    await page.goto(`${BASE}/cards`);
    await page.getByLabel("Apelido (nunca o número)").fill("Azul");
    await page.getByLabel("Dia do fechamento").fill("25");
    await page.getByLabel("Dia do vencimento").fill("5");
    await submit(page, "Adicionar cartão");
    for (const [name, digits] of [["Farmácia", "1253200"], ["Remédio", "12532"]]) {
      await page.goto(`${BASE}/transactions/new`);
      await page.getByLabel("Valor (R$)").pressSequentially(digits);
      await page.getByRole("button", { name: "lanche" }).click();
      await page.getByLabel("Descrição").fill(name);
      await page.getByLabel("Pagamento").selectOption("credito");
      await page.locator("select[name=card]").selectOption({ label: "Azul" });
      await submit(page, "Salvar");
    }
    assert.equal(stored("Farmácia"), "1253200");
    assert.equal(stored("Remédio"), "12532");

    await page.goto(`${BASE}/cards`);
    await page.getByText("R$ 12.657,32").waitFor();
    await page.getByText("Ver parcelas").click();
    await noOverflow(page, "fatura 360");
    await page.screenshot({ path: `${SHOTS}/fatura-360.png`, fullPage: true });
    await page.getByRole("link", { name: "Editar Farmácia" }).click();
    const total = page.getByLabel("Valor total da compra (R$)");
    assert.equal(await total.inputValue(), "R$ 12.532,00");
    await submit(page, "Salvar correção");
    assert.equal(stored("Farmácia"), "1253200", "salvar sem mexer preserva o valor");
    await page.goto(page.url().replace("?ok=salvo", "?edit=1"));
    await total.fill("");
    await total.pressSequentially("12532");
    await noOverflow(page, "edição 360");
    await submit(page, "Salvar correção");
    assert.equal(stored("Farmácia"), "12532");
    await page.goto(`${BASE}/cards`);
    await page.getByText("R$ 250,64").waitFor();

    await page.getByText("Ver parcelas").click();
    await page.getByRole("link", { name: "Excluir Farmácia" }).click();
    await page.getByText("Excluir a despesa Farmácia no valor de R$ 125,32?").waitFor();
    await noOverflow(page, "confirmação 360");
    await page.screenshot({ path: `${SHOTS}/excluir-360.png` });
    await page.getByRole("link", { name: "Cancelar" }).click();
    assert.equal(stored("Farmácia"), "12532");
    await page.getByText("Ver parcelas").click();
    await page.getByRole("link", { name: "Excluir Farmácia" }).click();
    await submit(page, "Confirmar exclusão");
    assert.equal(stored("Farmácia"), "");
    await page.goto(`${BASE}/cards`);
    await page.locator(".invoice strong", { hasText: "R$ 125,32" }).waitFor();
    // A parcela aparece no mês do vencimento da fatura; "previsto" lista todos os meses.
    await page.goto(`${BASE}/transactions?status=planned`);
    assert.equal(await page.getByRole("link", { name: "Excluir Remédio" }).count(), 1);
    await noOverflow(page, "lançamentos 360");
    await page.screenshot({ path: `${SHOTS}/lancamentos-360.png`, fullPage: true });
  });

  await step("campo vazio no pagamento da fatura continua pagando tudo", async () => {
    await page.goto(`${BASE}/cards`);
    assert.equal(await page.getByLabel("Valor (vazio = tudo)").inputValue(), "");
    await submit(page, "Pagar fatura");
    assert.equal(sql("SELECT status FROM transactions WHERE description='Remédio'"), "settled");
  });

  await step("telas em 320 e 430 px sem rolagem horizontal", async () => {
    for (const width of [320, 430]) {
      await page.setViewportSize({ width, height: 740 });
      for (const path of ["/dashboard", "/transactions", "/transactions/new", "/reports", "/budget", "/cards", "/goals", "/settings", "/more", "/account"]) {
        await page.goto(BASE + path);
        await noOverflow(page, `${path} ${width}`);
      }
    }
    await page.setViewportSize({ width: 360, height: 740 });
  });

  await step("servidor fora do ar: avisa que os valores podem estar desatualizados", async () => {
    const other = await browser.newContext({ viewport: { width: 360, height: 740 }, serviceWorkers: "block" });
    await other.addCookies(await phone.context.cookies());
    const tab = await other.newPage();
    await tab.goto(`${BASE}/dashboard`);
    await tab.route("**/live/version", (r) => r.abort());
    await tab.getByText("Sem contato com o servidor.").waitFor({ timeout: 8000 });
    await tab.unroute("**/live/version");
    await tab.getByText("Sem contato com o servidor.").waitFor({ state: "hidden", timeout: 8000 });
    await other.close();
  });

  await step("logout: a sessão acaba e nada privado fica no aparelho", async () => {
    await page.goto(`${BASE}/more`);
    await submit(page, "Sair");
    await page.goto(`${BASE}/dashboard`);
    await page.getByRole("button", { name: "Entrar" }).waitFor();
    assert.ok((await cached()).every((p) => p.startsWith("/static/")));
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

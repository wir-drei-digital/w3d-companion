// Reads and photographs the page of the real window on Windows, through the
// debugging port of WebView2. Called by release/try-windows.ps1.
import { chromium } from 'playwright';

const [name, picture] = process.argv.slice(2);
const until = Date.now() + 60_000;

async function windowPage() {
  for (;;) {
    try {
      const browser = await chromium.connectOverCDP('http://127.0.0.1:9222');
      const page = browser.contexts().flatMap((c) => c.pages())[0];
      if (page) return { browser, page };
      await browser.close();
    } catch (e) {
      if (Date.now() > until) throw e;
    }
    if (Date.now() > until) throw new Error('The window shows no page.');
    await new Promise((r) => setTimeout(r, 1000));
  }
}

const { browser, page } = await windowPage();
const expected = { '2-first': 'Workspace', '3-workspace': 'bexio' }[name];
const problems = [];
page.on('console', (m) => m.type() === 'error' && problems.push(m.text()));
page.on('pageerror', (e) => problems.push(String(e)));
await page.getByText(expected).first().waitFor({ timeout: 60_000 });
await page.waitForTimeout(3000);
console.log(`address: ${page.url()}`);
console.log((await page.locator('body').innerText()).replace(/\n+/g, '\n'));
await page.screenshot({ path: picture });
console.log(`errors of the page: ${JSON.stringify(problems)}`);
await browser.close();
process.exit(problems.length ? 1 : 0);

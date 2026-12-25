// Pictures of the window for docs/screens: the page with the fake backend in a
// headless browser, light and dark. Never a picture of the screen of the
// machine. Run with `npm run screens`.
import { mkdirSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from 'playwright';
import { build, preview } from 'vite';

const app = join(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(app, '..', 'docs', 'screens');
mkdirSync(out, { recursive: true });

await build({ root: app, configFile: join(app, 'vite.screens.config.ts'), logLevel: 'warn' });
const server = await preview({
  root: app,
  configFile: join(app, 'vite.screens.config.ts'),
  preview: { port: 4179, strictPort: true, host: '127.0.0.1' },
});
const base = 'http://127.0.0.1:4179/screens.html';

/** «Verbinden» on the main screen with the address of the samples. */
async function connectInBrowser(page) {
  await page.getByRole('button', { name: 'Verbinden' }).click();
  await page.getByLabel('Adresse deiner Cloud:').fill('muster.wirdrei.cloud');
  await page.getByRole('button', { name: 'Verbinden' }).click();
}

const shots = [
  { name: 'first', scenario: 'first', act: async () => {} },
  {
    name: 'main',
    scenario: 'main',
    // One row with an error: the release has no file for this system.
    act: async (page) => {
      await page.locator('li[data-tool="twentycrm"] button', { hasText: 'Installieren' }).click();
      await page.locator('li[data-tool="twentycrm"] [role="alert"]').waitFor();
    },
  },
  {
    name: 'login-key',
    scenario: 'main',
    act: async (page) => {
      await page.locator('li[data-tool="klaviyo"] button', { hasText: 'Anmelden' }).click();
      await page.locator('li[data-tool="klaviyo"] input[type="password"]').fill('beispielschluessel');
    },
  },
  {
    name: 'row-open',
    scenario: 'main',
    // Two rows opened: the rest of the state, the long sentences, the rare actions.
    act: async (page) => {
      await page.getByRole('button', { name: 'Mehr zu Klaviyo' }).click();
      await page.getByRole('button', { name: 'Mehr zu bexio' }).click();
      await page.locator('li[data-tool="bexio"] button', { hasText: 'Abmelden' }).waitFor();
    },
  },
  {
    name: 'login-browser',
    scenario: 'main',
    // A sign-in that waits for the browser, with the line the CLI printed.
    act: async (page) => {
      await page.evaluate(() => (window.backend.holdBrowserLogin = true));
      await page.getByRole('button', { name: 'Mehr zu Outlook' }).click();
      await page.locator('li[data-tool="m365"] button', { hasText: 'Anmelden' }).click();
      await page.locator('li[data-tool="m365"] button', { hasText: 'Abbrechen' }).waitFor();
      await page.evaluate(() =>
        window.backend.emitLine('m365', 'https://microsoft.com/devicelogin, Code H7KQ-2M4P'),
      );
      await page.locator('li[data-tool="m365"] .login-line').waitFor();
    },
  },
  {
    name: 'note',
    scenario: 'note',
    // The note of the first start, above an ICM whose tools are all in order.
    act: async (page) => {
      await page.getByRole('button', { name: 'Ausblenden' }).waitFor();
    },
  },
  {
    name: 'first-error',
    scenario: 'first',
    // The core refuses the address: the error sits in the tile it belongs to.
    act: async (page) => {
      await page.evaluate(() => {
        window.backend.scenario.failures = {
          cloud_browser_start:
            '«http://muster.wirdrei.cloud» ist keine Adresse einer Cloud: nur https ist erlaubt',
        };
      });
      await page.getByLabel('Adresse deiner Cloud:').fill('http://muster.wirdrei.cloud');
      await page.getByRole('button', { name: 'Mit der Cloud verbinden' }).click();
      await page.getByRole('alert').waitFor();
    },
  },
  {
    name: 'cloud-connected',
    scenario: 'connected',
    act: async (page) => {
      await page.getByRole('button', { name: 'Trennen' }).waitFor();
    },
  },
  {
    name: 'cloud-icms',
    scenario: 'connected-code',
    // Connected by code: the list of the cloud stays empty, and the hint says why.
    act: async (page) => {
      await page.getByRole('button', { name: 'Workspaces der Cloud' }).click();
      await page.getByText('mit einem Code verbunden').waitFor();
    },
  },
  {
    name: 'cloud-fetch-list',
    scenario: 'cloud-list',
    // The ICMs of the cloud, each with its git host and «Holen».
    act: async (page) => {
      await page.getByRole('button', { name: 'Workspaces der Cloud' }).click();
      await page.locator('li[aria-label="Muster Bau"] button', { hasText: 'Holen' }).waitFor();
    },
  },
  {
    name: 'cloud-fetch-busy',
    scenario: 'cloud-list',
    // git fetches: the calm waiting line, its last line and «Abbrechen».
    act: async (page) => {
      await page.evaluate(() => window.backend.hold('cloud_fetch'));
      await page.getByRole('button', { name: 'Workspaces der Cloud' }).click();
      await page.locator('li[aria-label="Muster Bau"] button', { hasText: 'Holen' }).click();
      await page.locator('li[aria-label="Muster Bau"] button', { hasText: 'Abbrechen' }).waitFor();
      await page.evaluate(() => window.backend.emitFetchLine('icm_1', "Cloning into 'muster-bau'..."));
      await page.locator('li[aria-label="Muster Bau"] .login-line').waitFor();
    },
  },
  {
    name: 'cloud-fetch-errors',
    scenario: 'cloud-list',
    // Two fetches that failed, each sentence in its row: git missing, no access.
    act: async (page) => {
      await page.evaluate(() => {
        const f = window.fetchFailures;
        window.backend.scenario.failures = {
          'cloud_fetch:icm_1': f['git fehlt'],
          'cloud_fetch:icm_2': f['kein Zugang'].replace('«Muster Bau»', '«Muster Treuhand»'),
        };
      });
      await page.getByRole('button', { name: 'Workspaces der Cloud' }).click();
      for (const name of ['Muster Bau', 'Muster Treuhand']) {
        await page.locator(`li[aria-label="${name}"] button`, { hasText: 'Holen' }).click();
        await page.locator(`li[aria-label="${name}"] [role="alert"]`).waitFor();
      }
    },
  },
  {
    name: 'cloud-fetch-signin',
    scenario: 'cloud-list',
    // The sign-in at the git host failed; the folder was not empty.
    act: async (page) => {
      await page.evaluate(() => {
        const f = window.fetchFailures;
        window.backend.scenario.failures = {
          'cloud_fetch:icm_1': f['Anmeldung beim git-Server'],
          'cloud_fetch:icm_2': f['Ordner nicht leer'].replace('muster-bau', 'muster-treuhand'),
        };
      });
      await page.getByRole('button', { name: 'Workspaces der Cloud' }).click();
      for (const name of ['Muster Bau', 'Muster Treuhand']) {
        await page.locator(`li[aria-label="${name}"] button`, { hasText: 'Holen' }).click();
        await page.locator(`li[aria-label="${name}"] [role="alert"]`).waitFor();
      }
    },
  },
  {
    name: 'cloud-browser-wait',
    scenario: 'main',
    // «Verbinden»: the cloud is open in the browser, the window waits calmly.
    act: async (page) => {
      await page.evaluate(() => window.backend.hold('cloud_browser_wait'));
      await connectInBrowser(page);
      await page.getByRole('button', { name: 'Mit Code verbinden' }).waitFor();
    },
  },
  {
    name: 'cloud-browser-manual',
    scenario: 'main',
    // The browser did not open: the address to copy.
    act: async (page) => {
      await page.evaluate(() => {
        window.backend.scenario.browserOpens = false;
        window.backend.hold('cloud_browser_wait');
      });
      await connectInBrowser(page);
      await page.getByRole('button', { name: 'Adresse kopieren' }).waitFor();
    },
  },
  {
    name: 'cloud-browser-errors',
    scenario: 'main',
    // No confirmation came in time: the sentence under the form.
    act: async (page) => {
      await page.evaluate(() => {
        window.backend.scenario.failures = { cloud_browser_wait: window.signInFailures['Zeit abgelaufen'] };
      });
      await connectInBrowser(page);
      await page.getByRole('alert').waitFor();
    },
  },
  {
    name: 'cloud-browser-refused',
    scenario: 'main',
    // The cloud turned the code away.
    act: async (page) => {
      await page.evaluate(() => {
        window.backend.scenario.failures = { cloud_browser_wait: window.signInFailures['abgelehnt'] };
      });
      await connectInBrowser(page);
      await page.getByRole('alert').waitFor();
    },
  },
  {
    name: 'cloud-revoked',
    scenario: 'revoked',
    // The laptop was ended in the cloud: «nicht mehr verbunden».
    act: async (page) => {
      await page.getByRole('button', { name: 'Neu verbinden' }).waitFor();
    },
  },
  {
    name: 'cloud-code',
    scenario: 'waiting',
    // «Mit Code verbinden»: the device code for a machine without a browser.
    act: async (page) => {
      await page.evaluate(() => window.backend.hold('cloud_browser_wait'));
      await connectInBrowser(page);
      await page.getByRole('button', { name: 'Mit Code verbinden' }).click();
      await page.getByText('WXYZ-2345').waitFor();
    },
  },
];

const browser = await chromium.launch();
try {
  for (const scheme of ['light', 'dark']) {
    const context = await browser.newContext({
      viewport: { width: 760, height: 600 },
      deviceScaleFactor: 2,
      colorScheme: scheme,
      // No picture catches a transition half way.
      reducedMotion: 'reduce',
    });
    for (const shot of shots) {
      const page = await context.newPage();
      await page.goto(`${base}?scenario=${shot.scenario}`);
      await page.locator('h1').first().waitFor();
      await shot.act(page);
      // No pointer on a button: the picture shows the resting state.
      await page.mouse.move(0, 0);
      // The bundled fonts are loaded before the picture is taken.
      await page.evaluate(() => document.fonts.ready);
      const file = join(out, `${shot.name}-${scheme}.png`);
      await page.screenshot({ path: file, fullPage: true });
      console.log(file);
      await page.close();
    }
    await context.close();
  }
} finally {
  await browser.close();
  await new Promise((resolve) => server.httpServer.close(resolve));
}

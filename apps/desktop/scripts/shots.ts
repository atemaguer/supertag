/**
 * Screenshots of the desktop window's main states, from the preview's sample data, so a UI change
 * can be looked at before it is reported.
 *
 *   pnpm --filter @supertag/desktop shots [STATE...]
 *
 * It serves the renderer with Vite on a free port, opens `?preview` in the installed Chrome
 * (headless, through playwright-core), and writes one PNG per state to `apps/desktop/.shots/`,
 * which git ignores. It never starts Electron. It exits 1 when a state does not render: the page
 * throws, or what the state is meant to show is missing.
 */
import { mkdir, rm } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chromium, type Page } from "playwright-core";
import { createServer } from "vite";
import { TRAFFIC_LIGHT_POSITION } from "../electron/window-chrome";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const out = path.join(root, ".shots");

interface State {
  name: string;
  /** Preview parameters after `?preview`, such as `many` or `update=ready`. */
  query?: string;
  size?: { width: number; height: number };
  /** What the window remembers from before, such as the sidebar folded into its rail. */
  storage?: Record<string, string>;
  /** Brings the window into the state. */
  act?(page: Page): Promise<void>;
  /** What must be in the page for the state to count as rendered. */
  expect: string[];
  /** A panel over the page: it must be opaque and lie wholly inside the window. */
  surface?: string;
}

const wide = { width: 1280, height: 820 };
const narrow = { width: 900, height: 700 };
const row = (name: string) => `#sidebar button[aria-label^="${name}"]`;

const states: State[] = [
  {
    name: "default",
    expect: [
      '#sidebar img[alt="SuperTag"]',
      row("finch"),
      ".timeline .bubble",
      ".worked-for",
      ".composer-where",
      ".composer textarea",
    ],
  },
  {
    name: "work-guidance",
    query: "work",
    size: narrow,
    act: async (page) => {
      await page.click(".timeline .work-toggle", { timeout: 5_000 });
      await page.fill('.work-detail input[aria-label="Guide Run"]', "Start with SQLite.", {
        timeout: 5_000,
      });
    },
    expect: [".work-detail .work-controls", ".work-detail form"],
  },
  {
    name: "inspector",
    act: (page) => page.click("button.identity-pill"),
    expect: ["#tag-details", "#tag-details .avatar"],
  },
  {
    // Two saved Gateways with their addresses, one selected, and every action.
    name: "gateway-selector",
    query: "gateways",
    act: (page) => page.click("#sidebar button.connection"),
    expect: [
      '[role="menu"] [role="menuitemradio"] >> nth=1',
      '[role="menuitem"]:has-text("Manage Gateways")',
    ],
    surface: '[role="menu"]',
  },
  {
    name: "many-tags",
    query: "many",
    expect: [`${row("finch")}[data-lead]`, ".tag-row >> nth=15"],
  },
  {
    name: "no-lead",
    query: "nolead",
    expect: [".tag-row >> nth=3", ":root:not(:has(.tag-row[data-lead]))"],
  },
  {
    name: "needs-you",
    act: (page) => page.click(row("wren")),
    expect: [`${row("wren")}[aria-current="true"]`, ".timeline .bubble", ".needs-you"],
  },
  {
    // A Tag without a Workspace, whose turn runs on another Worker Host.
    name: "runs-elsewhere",
    act: (page) => page.click(row("moss")),
    expect: [`${row("moss")}[aria-current="true"]`, ".composer-where"],
  },
  {
    name: "approval",
    act: (page) => page.click(row("moss")),
    expect: [".needs-you .needs-you-detail", '.needs-you button:has-text("Approve once")'],
  },
  {
    name: "approval-deny",
    act: async (page) => {
      await page.click(row("moss"));
      await page.click('.needs-you button:has-text("Deny")');
    },
    expect: [".needs-you input:focus"],
  },
  {
    name: "approval-decided",
    act: async (page) => {
      await page.click(row("moss"));
      await page.click('.needs-you button:has-text("Approve once")');
    },
    expect: [".needs-you-decided", ":root:not(:has(.needs-you))"],
  },
  {
    name: "replying",
    act: async (page) => {
      await page.click(row("wren"));
      await page.click('.needs-you button:has-text("Reply")');
    },
    expect: [".composer-reply", ".composer textarea:focus"],
  },
  {
    name: "narrow-approval",
    size: narrow,
    act: (page) => page.click(row("moss")),
    expect: [".needs-you .needs-you-detail"],
  },
  { name: "narrow", size: narrow, expect: [row("finch"), ".timeline .bubble"] },
  {
    name: "narrow-inspector",
    size: narrow,
    act: (page) => page.click("button.identity-pill"),
    expect: ["#tag-details"],
  },
  { name: "narrow-many-tags", query: "many", size: narrow, expect: [".tag-row >> nth=15"] },
  {
    name: "search",
    act: (page) => page.click('#sidebar button[aria-label="Search"]'),
    expect: ['[role="dialog"] input'],
    surface: '[role="dialog"]',
  },
  {
    name: "rail-gateway-selector",
    query: "gateways",
    storage: { "supertag.desktop.sidebar": "rail" },
    act: (page) => page.click("#sidebar button.connection"),
    expect: ['[role="menu"] [role="menuitemradio"] >> nth=1'],
    surface: '[role="menu"]',
  },
  {
    name: "new-tag",
    act: (page) => page.click('#sidebar button[aria-label="New Tag"]'),
    expect: ['[role="dialog"] input'],
    surface: '[role="dialog"]',
  },
  {
    name: "add-gateway",
    query: "gateways",
    act: async (page) => {
      await page.click("#sidebar button.connection");
      await page.click('[role="menuitem"]:has-text("Manage Gateways")');
      await page.click('[role="dialog"] button:has-text("Add Gateway")');
    },
    expect: ['[role="dialog"] input[type="password"], [role="dialog"] form input'],
    surface: '[role="dialog"]',
  },
  {
    name: "rail",
    storage: { "supertag.desktop.sidebar": "rail" },
    expect: ['#sidebar[data-mode="rail"]', row("finch")],
  },
  {
    name: "update-banner",
    query: "update=ready",
    expect: [".update-banner", ".sidebar-update", ".settings-button[data-pending]"],
  },
  {
    name: "settings",
    act: (page) => page.click('#sidebar button[aria-label="Settings"]'),
    expect: [
      '[role="dialog"] [role="tab"][aria-selected="true"]:has-text("General")',
      ".segmented",
    ],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-notifications",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("Notifications")');
    },
    expect: [
      '[role="dialog"] h2:has-text("Notifications")',
      '.segmented [aria-checked="true"]:has-text("All messages")',
    ],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-shortcuts",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("Keyboard shortcuts")');
    },
    expect: ['[role="dialog"] h2:has-text("Keyboard shortcuts")', ".settings-row kbd >> nth=5"],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-updates",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("Updates")');
    },
    expect: [
      '[role="dialog"] h2:has-text("Updates")',
      '.settings-row button:has-text("Check for updates")',
    ],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-about",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("About")');
    },
    expect: ['[role="dialog"] h2:has-text("About")', ".settings-value >> nth=1"],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-gateways",
    query: "gateways",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("Gateways")');
    },
    expect: [
      '[role="dialog"] h2:has-text("Gateways")',
      '.settings-row button:has-text("Disconnect")',
    ],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-tags",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("Tags")');
    },
    expect: ['[role="dialog"] h2:has-text("Tags")', ".settings-row .avatar >> nth=3"],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-hosts",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("Worker Hosts")');
    },
    expect: ['[role="dialog"] h2:has-text("Worker Hosts")', '.settings-value:has-text("1 ready")'],
    surface: '[role="dialog"]',
  },
  {
    name: "settings-permissions",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.click('[role="dialog"] [role="tab"]:has-text("Permissions")');
    },
    expect: ['[role="dialog"] h2:has-text("Permissions")', ".settings-card >> nth=3"],
    surface: '[role="dialog"]',
  },
  {
    // An update ready and a Gateway on another release: the gear is dotted and opens Updates.
    name: "settings-update",
    query: "update=ready&gateway=0.3.3",
    act: (page) => page.keyboard.press("Meta+,"),
    expect: [
      '[role="dialog"] h2:has-text("Updates")',
      'button:has-text("Restart to update") >> nth=0',
      ".settings-button[data-pending]",
    ],
  },
  {
    name: "settings-search",
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.fill('[role="dialog"] input[type="search"]', "gateway");
    },
    expect: ['[role="dialog"] .settings-found >> nth=1'],
  },
  {
    name: "narrow-settings",
    size: narrow,
    act: (page) => page.click('#sidebar button[aria-label="Settings"]'),
    expect: ['[role="dialog"] select', ".segmented"],
    surface: '[role="dialog"]',
  },
  {
    name: "narrow-settings-tags",
    size: narrow,
    act: async (page) => {
      await page.click('#sidebar button[aria-label="Settings"]');
      await page.selectOption('[role="dialog"] select', "tags");
    },
    expect: ['[role="dialog"] h2:has-text("Tags")'],
  },
];

async function main() {
  const wanted = process.argv.slice(2);
  const unknown = wanted.filter((name) => !states.some((state) => state.name === name));
  if (unknown.length) {
    const names = states.map((state) => state.name).join(", ");
    console.error(`Unknown state: ${unknown.join(", ")}. States: ${names}`);
    process.exit(2);
  }
  const chosen = wanted.length ? states.filter((state) => wanted.includes(state.name)) : states;
  if (!wanted.length) await rm(out, { recursive: true, force: true });
  await mkdir(out, { recursive: true });

  // Port 0 lets the system choose a free one, so this never collides with `dev` on 1420.
  const server = await createServer({
    root,
    logLevel: "error",
    server: { host: "127.0.0.1", port: 0, strictPort: true },
  });
  await server.listen();
  const address = server.httpServer?.address();
  if (!address || typeof address === "string") throw new Error("Vite did not report its port");
  const origin = `http://127.0.0.1:${address.port}`;

  const failures: string[] = [];
  let browser: Awaited<ReturnType<typeof chromium.launch>> | undefined;
  try {
    browser = await chromium.launch({ channel: "chrome", headless: true });
    for (const state of chosen) {
      const context = await browser.newContext({
        viewport: state.size ?? wide,
        deviceScaleFactor: 2,
        // A still frame: the typing dots and transitions hold their resting state.
        reducedMotion: "reduce",
        colorScheme: "dark",
      });
      if (state.storage)
        await context.addInitScript((entries) => {
          for (const [key, value] of Object.entries(entries)) localStorage.setItem(key, value);
        }, state.storage);
      const page = await context.newPage();
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      try {
        await page.goto(`${origin}/?preview${state.query ? `&${state.query}` : ""}`);
        await page.waitForSelector(".tag-row", { timeout: 20_000 });
        await page.evaluate(() => document.fonts.ready);
        // Chrome draws no window controls: stand-ins show where macOS puts them over the page.
        await page.evaluate(({ x, y }) => {
          for (const [index, colour] of ["#ff5f57", "#febc2e", "#28c840"].entries()) {
            const light = document.createElement("i");
            light.style.cssText = `position:fixed;z-index:99;left:${x + index * 20}px;top:${y}px;width:12px;height:12px;border-radius:50%;background:${colour};pointer-events:none`;
            document.body.append(light);
          }
        }, TRAFFIC_LIGHT_POSITION);
        await state.act?.(page);
        for (const selector of state.expect)
          await page.waitForSelector(selector, { state: "attached", timeout: 5_000 });
        // Let the transcript settle at its end and menus finish opening.
        await page.waitForTimeout(600);
        if (state.surface) {
          const problem = await page
            .locator(state.surface)
            .first()
            .evaluate((panel) => {
              const box = panel.getBoundingClientRect();
              const fill = getComputedStyle(panel).backgroundColor;
              if (/^(transparent|rgba\(.*,\s*0\))$/.test(fill)) return "has no background";
              if (box.left < 0 || box.top < 0 || box.right > innerWidth || box.bottom > innerHeight)
                return "is clipped by the window";
              return "";
            });
          if (problem) throw new Error(`${state.surface} ${problem}`);
        }
        if (errors.length) throw new Error(errors.join("; "));
        await page.screenshot({ path: path.join(out, `${state.name}.png`) });
        console.log(`ok    ${state.name}`);
      } catch (error) {
        failures.push(state.name);
        const reason = error instanceof Error ? error.message.split("\n")[0] : String(error);
        console.error(`FAIL  ${state.name}: ${reason}`);
      } finally {
        await context.close();
      }
    }
  } finally {
    await browser?.close();
    await server.close();
  }
  const dir = path.relative(process.cwd(), out) || ".";
  console.log(`${chosen.length - failures.length} of ${chosen.length} states in ${dir}`);
  if (failures.length) process.exit(1);
}

main().catch((error) => {
  console.error(error);
  process.exit(1);
});

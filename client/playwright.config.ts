import { defineConfig, devices } from '@playwright/test';
import { CLAIM_TIMEOUT_SECS } from './e2e/support/claimTimeout';

const PORT = Number(process.env.CLIENT_PORT ?? 5173);
const BASE_URL = `http://localhost:${PORT}`;

/**
 * The smoke test runs against a real stack: SpacetimeDB, the published module, the
 * seeded demo book and the client. `scripts/deploy.sh local` is exactly that, so it
 * is the webServer command rather than a second, parallel way to start things that
 * could drift from the one humans use.
 *
 * `reuseExistingServer` keeps a developer's already-running `deploy.sh local` — the
 * usual state while working on a test — instead of failing on the busy port. CI has
 * nothing running, so it always starts its own.
 */
export default defineConfig({
  testDir: './e2e',
  fullyParallel: false,
  workers: 1,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 1 : 0,
  reporter: process.env.CI ? [['github'], ['list']] : [['list']],
  timeout: 60_000,
  expect: { timeout: 15_000 },

  use: {
    baseURL: BASE_URL,
    trace: 'retain-on-failure',
  },

  /**
   * One project per named gate, so `verify.sh` can report them as separate stages
   * and so a broken authorization check does not show up under a name that says
   * "smoke". They share one `webServer` — running them in one invocation each
   * would bring the whole stack up twice.
   *
   * Everything but `chromium` declares no browser: they drive the SDK from Node.
   */
  projects: [
    {
      name: 'chromium',
      testMatch: /smoke\.spec\.ts$/,
      use: { ...devices['Desktop Chrome'] },
    },
    { name: 'auth-reject', testMatch: /auth-reject\.spec\.ts$/ },
    { name: 'answer-key', testMatch: /answer-key\.spec\.ts$/ },
    { name: 'quiz-gate', testMatch: /quiz-gate\.spec\.ts$/ },
    { name: 'anonymous', testMatch: /anonymous\.spec\.ts$/ },
    { name: 'works', testMatch: /works\.spec\.ts$/ },
    { name: 'owner-state', testMatch: /owner-state\.spec\.ts$/ },
    {
      name: 'work-routes',
      testMatch: /work-routes\.spec\.ts$/,
      use: { ...devices['Desktop Chrome'] },
    },
  ],

  webServer: {
    command: '../scripts/deploy.sh local',
    // A worker's claim on a request runs out after this long (M19.3), instead of the
    // hosted build's ten minutes, so `works` can watch a stale claim be released.
    env: { BOC_CLAIM_TIMEOUT_SECS: String(CLAIM_TIMEOUT_SECS) },
    url: BASE_URL,
    reuseExistingServer: !process.env.CI,
    // Cold start is a wasm build plus a module publish plus the seed.
    timeout: 300_000,
    stdout: 'pipe',
    stderr: 'pipe',
  },
});

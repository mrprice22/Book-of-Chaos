/**
 * How long a worker's claim on a request lasts on the e2e stack (M19.3), in seconds.
 *
 * `playwright.config.ts` builds the module with it (`BOC_CLAIM_TIMEOUT_SECS`), and
 * `works.spec.ts` waits it out to watch a stale claim be released. It is long enough
 * that a claim made by a test does not run out while that test is still using it.
 * The hosted build sets nothing and keeps the module's ten minutes.
 */
export const CLAIM_TIMEOUT_SECS = 20;

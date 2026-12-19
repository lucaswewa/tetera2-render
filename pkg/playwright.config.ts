// Playwright's configuration: the repository's page, which `cargo xtask e2e` serves on a port of
// its own and names in TETERA2_RENDER_PAGE. It runs in the Edge that Windows 11 has, the same
// Chromium as WebView2's, so no browser is downloaded (tetera2's ADR-0005).
import { defineConfig } from '@playwright/test'

const page = process.env.TETERA2_RENDER_PAGE
if (page === undefined) {
  throw new Error('TETERA2_RENDER_PAGE is unset: run the specs with `cargo xtask e2e`')
}

export default defineConfig({
  testDir: 'e2e',
  fullyParallel: true,
  forbidOnly: true,
  retries: 0,
  reporter: [['list']],
  use: {
    channel: 'msedge',
    baseURL: page,
    trace: 'retain-on-failure',
  },
})

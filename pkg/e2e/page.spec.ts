import { readFileSync } from 'node:fs'
import { expect, test } from '@playwright/test'

/** The package's version, which the worker reports: the package and its crates share it. */
const { version } = JSON.parse(
  readFileSync(new URL('../package.json', import.meta.url), 'utf8'),
) as {
  version: string
}

test('the worker starts, loads the wasm and reports its version', async ({ page }) => {
  await page.goto('/')
  await expect(page.getByTestId('renderer-status')).toHaveText(`Ready, ${version}`)
  // The renderer runs in a worker of its own, from the package's build.
  const workers = page.workers().map((worker) => new URL(worker.url()).pathname)
  expect(workers).toContain('/dist/worker.js')
})

test('a wasm that fails to load is reported, not waited for', async ({ page }) => {
  await page.route('**/*.wasm', (route) => route.abort())
  await page.goto('/')
  await expect(page.getByTestId('renderer-status')).toHaveText(
    /^Failed: The renderer's worker didn't start: /,
  )
})

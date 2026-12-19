// ESLint's rules for the package: TypeScript's recommended rules, and tetera2's own. Prettier owns
// the layout, so its clashing rules are off.

import js from '@eslint/js'
import prettier from 'eslint-config-prettier'
import { defineConfig, globalIgnores } from 'eslint/config'
import tseslint from 'typescript-eslint'

export default defineConfig([
  globalIgnores(['dist/', 'test-results/', 'playwright-report/']),
  js.configs.recommended,
  tseslint.configs.recommended,
  {
    files: ['**/*.{js,ts}'],
    languageOptions: { ecmaVersion: 2023, sourceType: 'module' },
    rules: {
      eqeqeq: 'error',
      'no-console': 'error',
      // TypeScript knows what's defined; ESLint's own check doesn't know a worker's globals.
      'no-undef': 'off',
    },
  },
  prettier,
])

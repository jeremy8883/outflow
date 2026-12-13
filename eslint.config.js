import js from "@eslint/js";
import tsPlugin from "@typescript-eslint/eslint-plugin";
import tsParser from "@typescript-eslint/parser";
import reactHooks from "eslint-plugin-react-hooks";
import reactRefresh from "eslint-plugin-react-refresh";
import globals from "globals";

export default [
  { ignores: ["dist", "node_modules", ".claude"] },
  {
    files: ["**/*.{ts,tsx}"],
    languageOptions: {
      parser: tsParser,
      globals: {
        ...globals.browser,
        React: "readonly",
      },
      parserOptions: {
        ecmaVersion: "latest",
        sourceType: "module",
        ecmaFeatures: { jsx: true },
      },
    },
    plugins: {
      "@typescript-eslint": tsPlugin,
      "react-hooks": reactHooks,
      "react-refresh": reactRefresh,
    },
    rules: {
      ...js.configs.recommended.rules,
      ...tsPlugin.configs.recommended.rules,
      ...reactHooks.configs.recommended.rules,
      "react-refresh/only-export-components": "warn",
      "func-style": ["error", "expression", { allowArrowFunctions: true }],
      "prefer-arrow-callback": "error",
      "prefer-const": "warn",
      "no-var": "error",
      "@typescript-eslint/no-unused-vars": [
        "warn",
        { argsIgnorePattern: "^_" },
      ],
      "@typescript-eslint/no-explicit-any": "warn",
      "@typescript-eslint/consistent-type-definitions": ["error", "type"],
      // An empty array/object default on a query's `data` is a lie: it makes
      // *loading*, *errored*, and *genuinely-empty* all look identical, so the UI
      // renders "no data" when the read actually failed or hasn't resolved.
      // Capture the query object and gate on `isLoadingError` / `!query.data`,
      // then read `.data` once it's proven present. See CLAUDE.md, "An empty
      // array is not the same as 'no data'".
      "no-restricted-syntax": [
        "error",
        {
          selector:
            "VariableDeclarator[init.callee.name=/^use/] > ObjectPattern > Property[key.name='data'] > AssignmentPattern > ArrayExpression",
          message:
            "Don't default a query's `data` to `[]` — an empty array can't be told apart from loading or errored, so it reads as 'no data' when a read failed. Capture the query (`const q = useX()`), gate on `q.isLoadingError` / `!q.data`, then read `q.data`.",
        },
        {
          selector:
            "VariableDeclarator[init.callee.name=/^use/] > ObjectPattern > Property[key.name='data'] > AssignmentPattern > ObjectExpression",
          message:
            "Don't default a query's `data` to `{}` — an empty object can't be told apart from loading or errored. Capture the query, gate on `isLoadingError` / `!q.data`, then read `q.data`.",
        },
      ],
    },
  },
  {
    files: ["**/*.test.{ts,tsx}"],
    languageOptions: {
      globals: {
        describe: "readonly",
        it: "readonly",
        expect: "readonly",
        beforeEach: "readonly",
        afterEach: "readonly",
        beforeAll: "readonly",
        afterAll: "readonly",
        vi: "readonly",
      },
    },
  },
  {
    files: ["vite.config.ts", "*.config.{js,ts,cjs,mjs}"],
    languageOptions: {
      globals: {
        ...globals.node,
      },
    },
  },
];

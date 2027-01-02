import nextVitals from 'eslint-config-next/core-web-vitals';

const config = [
    ...nextVitals,
    {
        // Match Next's plugin scope so ESLint can also inspect standalone .cjs files.
        files: ['**/*.{js,jsx,mjs,ts,tsx,mts,cts}'],
        // Next 16.5 enables additional React Compiler diagnostics. Keep these
        // visible during migration without blocking the existing desktop UI;
        // rules-of-hooks and exhaustive-deps retain Next's default severity.
        rules: {
            'react-hooks/set-state-in-effect': 'warn',
            'react-hooks/purity': 'warn',
            'react-hooks/refs': 'warn',
            'react-hooks/preserve-manual-memoization': 'warn',
        },
    },
    {
        ignores: ['public/vision/engine.js', 'public/vision/vision_wasm_internal.js', 'modules/**', 'src-tauri/**', '**/target/**', 'tools/**', 'downloads/**', 'logs/**', 'coverage/**'],
    },
];

export default config;

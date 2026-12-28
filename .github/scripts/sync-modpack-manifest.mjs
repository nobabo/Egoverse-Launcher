// Compatibility entry point. Never generate a manifest from unverified local files.
process.argv.push('--write')
await import('./build-distribution-assets.mjs')

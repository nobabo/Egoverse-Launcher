import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'

const root = path.resolve(process.argv[2] ?? '.tmp/release-assets')
const workspaceTemp = path.resolve('.tmp')
const relative = path.relative(workspaceTemp, root)
if (relative === '' || relative.startsWith('..') || path.isAbsolute(relative)) {
    throw new Error(`Release asset directory must be a child of ${workspaceTemp}`)
}

const required = [
    'config.zip',
    'distribution.json',
    'distribution.json.sig',
    'mods.zip',
    'shaders.zip',
    'egoverse.spdx.json'
]
const actual = fs
    .readdirSync(root, { withFileTypes: true })
    .filter((entry) => entry.isFile() && entry.name !== 'SHA256SUMS')
    .map((entry) => entry.name)
    .sort()
if (actual.join('\0') !== required.slice().sort().join('\0')) {
    throw new Error(`Release asset set mismatch. Expected ${required.join(', ')}; got ${actual.join(', ')}`)
}

const lines = actual.map((name) => {
    const data = fs.readFileSync(path.join(root, name))
    return `${crypto.createHash('sha256').update(data).digest('hex')}  ${name}`
})
fs.writeFileSync(path.join(root, 'SHA256SUMS'), `${lines.join('\n')}\n`, {
    encoding: 'utf8',
    flag: 'wx'
})
console.log(`Wrote checksums for ${actual.length} release assets`)

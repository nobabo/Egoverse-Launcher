import fs from 'node:fs'
import path from 'node:path'
import { signDistributionManifest } from './distribution-signature.mjs'
import { withDistributionKey } from './distribution-key.mjs'

const manifestPath = path.resolve(process.argv[2] ?? 'config/distribution.json')
const outputPath = path.resolve(process.argv[3] ?? '.tmp/signed-distribution/distribution.json.sig')
const publicKeyConfig = JSON.parse(fs.readFileSync('config/distribution.public-keys.json', 'utf8'))
const manifestBytes = fs.readFileSync(manifestPath)
const sidecar = withDistributionKey((keyId, privateKeyDer) =>
    signDistributionManifest(manifestBytes, keyId, privateKeyDer, publicKeyConfig)
)
fs.mkdirSync(path.dirname(outputPath), { recursive: true })
fs.writeFileSync(outputPath, `${JSON.stringify(sidecar, null, 2)}\n`, { encoding: 'utf8', flag: 'wx' })
console.log(`Signed distribution manifest with keyId ${sidecar.keyId}: ${sidecar.manifestSha256}`)

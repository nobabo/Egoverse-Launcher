import fs from 'node:fs'
import path from 'node:path'
import { signDistributionManifest } from './distribution-signature.mjs'
import { loadLocalDistributionKey } from './distribution-key.mjs'

const manifestPath = path.resolve(process.argv[2] ?? 'config/distribution.json')
const outputPath = path.resolve(process.argv[3] ?? '.tmp/signed-distribution/distribution.json.sig')
let keyId = String(process.env.DISTRIBUTION_ED25519_KEY_ID ?? '').trim()
let privateKeyValue = String(process.env.DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64 ?? '').trim()
if (!keyId && !privateKeyValue) {
    const local = loadLocalDistributionKey()
    keyId = local.keyId
    privateKeyValue = local.privateKeyDer.toString('base64')
}
if (!keyId || !privateKeyValue) {
    throw new Error('Approved Ed25519 keyId/private key environment is required')
}
const privateKeyDer = Buffer.from(privateKeyValue, 'base64')
if (privateKeyDer.toString('base64') !== privateKeyValue) {
    throw new Error('Ed25519 private key must be canonical base64 PKCS#8 DER')
}
const publicKeyConfig = JSON.parse(fs.readFileSync('config/distribution.public-keys.json', 'utf8'))
const manifestBytes = fs.readFileSync(manifestPath)
const sidecar = signDistributionManifest(manifestBytes, keyId, privateKeyDer, publicKeyConfig)
fs.mkdirSync(path.dirname(outputPath), { recursive: true })
fs.writeFileSync(outputPath, `${JSON.stringify(sidecar, null, 2)}\n`, { encoding: 'utf8', flag: 'wx' })
console.log(`Signed distribution manifest with keyId ${keyId}: ${sidecar.manifestSha256}`)

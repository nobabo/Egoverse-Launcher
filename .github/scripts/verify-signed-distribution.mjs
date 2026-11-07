import fs from 'node:fs'
import { verifyDistributionManifest } from './distribution-signature.mjs'

const manifestPath = process.argv[2] ?? 'config/distribution.json'
const signaturePath = process.argv[3] ?? 'distribution.json.sig'
const expectedTag = process.argv[4] ?? JSON.parse(fs.readFileSync(manifestPath, 'utf8')).releaseTag
const publicKeyConfig = JSON.parse(fs.readFileSync('config/distribution.public-keys.json', 'utf8'))
const manifest = verifyDistributionManifest(
    fs.readFileSync(manifestPath),
    JSON.parse(fs.readFileSync(signaturePath, 'utf8')),
    publicKeyConfig,
    expectedTag
)
console.log(`Verified distribution signature: tag ${manifest.releaseTag}, sequence ${manifest.sequence}`)

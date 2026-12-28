import fs from 'node:fs'
import { verifyDistributionManifest } from './distribution-signature.mjs'

const manifestPath = process.argv[2] ?? 'config/distribution.json'
const signaturePath = process.argv[3] ?? `${manifestPath}.sig`
const sources = JSON.parse(fs.readFileSync('config/distribution.sources.json', 'utf8'))
const expectedTag = process.argv[4] ??
    (process.env.GITHUB_REF_TYPE === 'tag' ? process.env.GITHUB_REF_NAME : sources.releaseTag)
if (!/^\d+\.\d+\.\d+$/.test(expectedTag)) throw new Error('Expected a numeric release tag')
const publicKeyConfig = JSON.parse(fs.readFileSync('config/distribution.public-keys.json', 'utf8'))
const manifest = verifyDistributionManifest(
    fs.readFileSync(manifestPath),
    JSON.parse(fs.readFileSync(signaturePath, 'utf8')),
    publicKeyConfig,
    expectedTag
)
if (manifest.sequence !== sources.sequence || manifest.releaseTag !== sources.releaseTag) {
    throw new Error('Distribution tag or sequence differs from the tracked release sources')
}
console.log(`Verified distribution signature: tag ${manifest.releaseTag}, sequence ${manifest.sequence}`)

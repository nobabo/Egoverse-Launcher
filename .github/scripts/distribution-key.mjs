import crypto from 'node:crypto'
import fs from 'node:fs'
import path from 'node:path'
import { spawnSync } from 'node:child_process'

function keyPath() {
    if (process.env.EGOVERSE_SIGNING_KEY_FILE) return path.resolve(process.env.EGOVERSE_SIGNING_KEY_FILE)
    if (!process.env.APPDATA) throw new Error('APPDATA or EGOVERSE_SIGNING_KEY_FILE is required')
    return path.join(process.env.APPDATA, 'egoverse-launcher', 'secrets', 'distribution-signing-key.json')
}

function dpapi(bytes, protect) {
    if (process.platform !== 'win32') throw new Error('Local signing keys require Windows DPAPI; use the signing environment variables on CI')
    const method = protect ? 'Protect' : 'Unprotect'
    const command = `Add-Type -AssemblyName System.Security; $raw = [Convert]::FromBase64String([Console]::In.ReadToEnd()); $result = [Security.Cryptography.ProtectedData]::${method}($raw, $null, [Security.Cryptography.DataProtectionScope]::CurrentUser); [Console]::Out.Write([Convert]::ToBase64String($result))`
    const result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', command], {
        input: bytes.toString('base64'), encoding: 'utf8', windowsHide: true
    })
    if (result.error || result.status !== 0) throw new Error('Windows DPAPI could not access the local signing key')
    return Buffer.from(result.stdout.trim(), 'base64')
}

export function loadLocalDistributionKey() {
    const stored = JSON.parse(fs.readFileSync(keyPath(), 'utf8'))
    if (stored.schemaVersion !== 1 || typeof stored.keyId !== 'string' || !stored.protectedPrivateKey) {
        throw new Error('Local signing key metadata is invalid')
    }
    return { keyId: stored.keyId, privateKeyDer: dpapi(Buffer.from(stored.protectedPrivateKey, 'base64'), false) }
}

export function createLocalDistributionKey(keyId) {
    const target = keyPath()
    if (fs.existsSync(target)) throw new Error('A local signing key already exists; refusing to overwrite it')
    if (!/^[a-z0-9-]+$/.test(keyId)) throw new Error('Signing key ID must use lowercase letters, numbers and hyphens')
    const { privateKey, publicKey } = crypto.generateKeyPairSync('ed25519')
    const publicJwk = publicKey.export({ format: 'jwk' })
    const stored = {
        schemaVersion: 1,
        keyId,
        protectedPrivateKey: dpapi(privateKey.export({ format: 'der', type: 'pkcs8' }), true).toString('base64')
    }
    fs.mkdirSync(path.dirname(target), { recursive: true })
    fs.writeFileSync(target, `${JSON.stringify(stored, null, 2)}\n`, { flag: 'wx' })
    return { schemaVersion: 1, keys: [{ keyId, publicKey: Buffer.from(publicJwk.x, 'base64url').toString('base64') }] }
}

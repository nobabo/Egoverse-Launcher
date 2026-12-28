import assert from 'node:assert/strict'
import test from 'node:test'
import { readArtifact, GITHUB_HOSTS } from '../.github/scripts/artifact-download.mjs'
import { withDistributionKey } from '../.github/scripts/distribution-key.mjs'

const url = 'https://github.com/example/release'

test('release downloads validate every redirect before requesting the next resource', async t => {
    const requests = []
    t.mock.method(globalThis, 'fetch', async (target, options) => {
        requests.push(target.href)
        assert.equal(options.redirect, 'manual')
        assert.ok(options.signal instanceof AbortSignal)
        return Response.redirect('https://github.com.example.test/redirect', 302)
    })
    for (const target of ['http://github.com/', 'https://user@github.com/', 'https://github.com:8080/', url]) {
        await assert.rejects(readArtifact(target, 8, GITHUB_HOSTS), /approved HTTPS origins/)
    }
    assert.deepEqual(requests, [url])
})

test('release downloads enforce declared and streamed byte limits', async t => {
    const downloads = [
        new Response('ok', { headers: { 'content-length': '100' } }),
        new Response('excess'),
        new Response('good')
    ]
    t.mock.method(globalThis, 'fetch', async () => downloads.shift())
    await assert.rejects(readArtifact(url, 4, GITHUB_HOSTS), /size limit/)
    await assert.rejects(readArtifact(url, 4, GITHUB_HOSTS), /size limit/)
    assert.equal((await readArtifact(url, 4, GITHUB_HOSTS)).toString(), 'good')
})

test('release signing fails closed and clears private key bytes even when signing fails', () => {
    const env = {}
    assert.throws(() => withDistributionKey(assert.fail, env), /environment is required/)
    env.DISTRIBUTION_ED25519_KEY_ID = 'test'
    env.DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64 = Buffer.from('test').toString('base64')
    let observed
    assert.throws(() => withDistributionKey((id, bytes) => {
        assert.equal(id, 'test')
        assert.equal(env.DISTRIBUTION_ED25519_PRIVATE_KEY_PKCS8_B64, undefined)
        observed = bytes
        throw new Error('test failure')
    }, env), /test failure/)
    assert.deepEqual(observed, Buffer.alloc(4))
})

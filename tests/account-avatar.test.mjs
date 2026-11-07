import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'
import { buildAccountAvatar, buildAccountAvatarSources, DEFAULT_ACCOUNT_AVATAR } from '../src/components/account-avatar.js'
import { renderLoginView } from '../src/views/login.js'

const account = { playerName: 'Notch', profileId: '069A79F4-44E9-4726-A5BE-FCA90E38AAF5' }

function openAvatars(t){
    const dom = new JSDOM('', { url: 'http://localhost/landing.html' })
    const loaders = []
    dom.window.Image = class {
        constructor(){
            this.naturalWidth = 160
            loaders.push(this)
        }
    }
    Object.assign(globalThis, { window: dom.window, document: dom.window.document, Node: dom.window.Node })
    t.after(() => {
        dom.window.close()
        delete globalThis.Node
        delete globalThis.document
        delete globalThis.window
    })
    return loaders
}

test('avatars prefer the Minecraft UUID and keep requests within configured image origins', async () => {
    const sources = buildAccountAvatarSources(account)
    assert.ok(sources.every(source => new URL(source).pathname.includes('069a79f444e94726a5befca90e38aaf5')))
    const { app: { security: { csp } } } = JSON.parse(await readFile(new URL('../src-tauri/tauri.conf.json', import.meta.url)))
    const allowedImages = csp.split(';').find(directive => directive.trim().startsWith('img-src ')).trim().split(/\s+/)
    for(const source of sources){
        assert.ok(allowedImages.includes(new URL(source).origin))
    }
    assert.match(buildAccountAvatarSources({ playerName: ' Alex_123 ' })[0], /\/Alex_123\/160\.png$/)
    assert.deepEqual(buildAccountAvatarSources({ playerName: '../../private', profileId: 'invalid' }), [])
    assert.deepEqual(buildAccountAvatarSources(null), [])
})

test('the local avatar stays visible until a remote avatar loads successfully', t => {
    const loaders = openAvatars(t)
    const image = buildAccountAvatar(account)
    assert.equal(image.getAttribute('src'), DEFAULT_ACCOUNT_AVATAR)
    assert.equal(loaders.length, 1)
    assert.equal(new URL(loaders[0].src).hostname, 'mc-heads.net')
    assert.equal(loaders[0].referrerPolicy, 'no-referrer')
    loaders[0].onload()
    assert.equal(image.src, loaders[0].src)
    assert.equal(image.alt, '')
    assert.equal(image.getAttribute('aria-hidden'), 'true')
})

test('a failed primary uses the backup and two failures retain the local avatar without retry loops', t => {
    const loaders = openAvatars(t)
    const image = buildAccountAvatar(account)
    const [loader] = loaders
    loader.onerror()
    assert.equal(new URL(loader.src).hostname, 'minotar.net')
    const lastSource = loader.src
    loader.onerror()
    assert.equal(loader.src, lastSource)

    assert.equal(image.getAttribute('src'), DEFAULT_ACCOUNT_AVATAR)
    const noAccount = buildAccountAvatar(null)
    assert.equal(noAccount.getAttribute('src'), DEFAULT_ACCOUNT_AVATAR)
    assert.equal(loaders.length, 1)
})

test('a successful backup is shown and a later display failure restores the bundled avatar', t => {
    const loaders = openAvatars(t)
    const image = buildAccountAvatar(account, { alt: '플레이어 헤드' })
    const loader = loaders[0]
    loader.onerror()
    loader.onload()
    assert.equal(image.src, loader.src)
    assert.equal(image.alt, '플레이어 헤드')
    assert.equal(image.hasAttribute('aria-hidden'), false)
    image.dispatchEvent(new window.Event('error'))
    assert.equal(image.getAttribute('src'), DEFAULT_ACCOUNT_AVATAR)
    image.dispatchEvent(new window.Event('error'))
    assert.equal(image.getAttribute('src'), DEFAULT_ACCOUNT_AVATAR)
})

test('the account page uses the same fallback when the skin service is unavailable', t => {
    const loaders = openAvatars(t)
    const view = renderLoginView({ bootstrap: { authSummary: { ...account, signedIn: true } }, pendingAction: null })
    const image = view.querySelector('[data-account-avatar]')
    assert.equal(image.getAttribute('src'), DEFAULT_ACCOUNT_AVATAR)
    loaders[0].onerror()
    loaders[0].onerror()
    assert.equal(image.getAttribute('src'), DEFAULT_ACCOUNT_AVATAR)
    assert.equal(image.alt, 'Notch 헤드 스킨')
})

import assert from 'node:assert/strict'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'
import { createInitialState } from '../src/app/state.js'
import { createModsController } from '../src/controllers/mods.js'
import { renderLandingView } from '../src/views/landing.js'
import { renderModsView, modrinthModsUrl } from '../src/views/mods.js'
import { modManifestEntry, requiredModPolicy } from '../.github/scripts/mod-policy.mjs'

const fixtureMods = [
    { fileName: 'core.jar', name: '필수 모드', version: '1.0', enabled: true, required: true, managed: true },
    { fileName: 'optional.jar', name: '선택 모드', version: '2.0', enabled: true, required: false, managed: true },
    { fileName: 'local.jar', name: '추가 모드', version: null, enabled: false, required: false, managed: false }
]

function openMods(t){
    const dom = new JSDOM()
    Object.assign(globalThis, { window: dom.window, document: dom.window.document, Node: dom.window.Node })
    t.after(() => {
        dom.window.close()
        delete globalThis.window
        delete globalThis.document
        delete globalThis.Node
    })
    const state = createInitialState()
    state.activeView = 'mods'
    state.bootstrap = { serverManifest: { minecraftVersion: '26.3' }, authSummary: { signedIn: true } }
    const render = () => document.body.replaceChildren(renderModsView(state))
    const getMods = t.mock.fn(async () => ({ mods: fixtureMods.map(mod => ({ ...mod })), canModify: true }))
    const setModEnabled = t.mock.fn(async (fileName, enabled) => ({
        mods: state.mods.map(mod => ({ ...mod, enabled: mod.fileName === fileName ? enabled : mod.enabled })),
        canModify: true
    }))
    window.egoverseLauncher = { getMods, setModEnabled }
    const showOverlay = t.mock.fn()
    const controller = createModsController({ state, render, showOverlay })
    render()
    return { state, render, controller, getMods, setModEnabled, showOverlay }
}

test('the main menu opens Mods in place of Exit and retains icon labels', t => {
    const { state } = openMods(t)
    document.body.replaceChildren(renderLandingView(state))
    const button = document.querySelector('#landing-mods-button')
    assert.equal(button.dataset.navTarget, 'mods')
    assert.equal(button.title, '모드')
    assert.equal(button.getAttribute('aria-label'), '모드')
    assert.equal(button.querySelector('img').getAttribute('src'), './assets/mods.svg')
    assert.equal(document.querySelector('#landing-exit-button'), null)
})

test('installed mods show required locks, current state, search, folder and compatible Modrinth links', async t => {
    const { state, controller, render } = openMods(t)
    await controller.refreshMods()
    assert.equal(document.querySelector('.mods-add__copy p').textContent, '26.3 패브릭 모드만 적용 가능합니다!')
    assert.equal(document.querySelector('[data-managed-directory]').textContent, '모드 폴더 열기')
    assert.equal(document.querySelector('#mods-modrinth-button').textContent, '모드린스에서 찾기')
    assert.equal(document.querySelectorAll('.mod-row').length, 3)
    const requiredSwitch = document.querySelector('[data-mod-file="core.jar"]')
    const optionalSwitch = document.querySelector('[data-mod-file="optional.jar"]')
    const tooltip = document.getElementById(requiredSwitch.getAttribute('aria-describedby'))
    assert.equal(requiredSwitch.disabled, true)
    assert.equal(requiredSwitch.hasAttribute('title'), false)
    assert.equal(tooltip.parentElement, requiredSwitch.parentElement)
    assert.equal(tooltip.getAttribute('role'), 'tooltip')
    assert.equal(tooltip.textContent, '필수 지정 모드입니다!')
    assert.equal(optionalSwitch.disabled, false)
    assert.equal(optionalSwitch.title, '선택 모드 비활성화')
    assert.equal(document.querySelector('[data-mod-file="local.jar"]').getAttribute('aria-checked'), 'false')
    assert.equal(document.querySelector('[data-managed-directory]').dataset.managedDirectory, 'mods')
    const link = new URL(document.querySelector('#mods-modrinth-button').dataset.modrinthUrl)
    assert.equal(link.origin, 'https://modrinth.com')
    assert.equal(link.pathname, '/discover/mods')
    assert.equal(link.searchParams.get('v'), '26.3')
    assert.equal(link.searchParams.get('g'), 'categories:fabric')
    assert.equal(document.querySelector('[name="required"]'), null)
    state.modSearch = 'optional.jar'
    render()
    assert.equal(document.querySelectorAll('.mod-row').length, 1)
    assert.match(document.querySelector('.mod-row').textContent, /선택 모드/)
})

test('Modrinth defaults to 26.3 and keeps the profile version in a single search parameter', t => {
    const { state, render } = openMods(t)
    state.bootstrap.serverManifest = null
    render()
    const fallback = new URL(document.querySelector('#mods-modrinth-button').dataset.modrinthUrl)
    assert.equal(fallback.searchParams.get('v'), '26.3')
    assert.equal(fallback.searchParams.get('g'), 'categories:fabric')
    assert.match(document.querySelector('.mods-add__copy p').textContent, /26\.3/)

    assert.equal(new URL(modrinthModsUrl(' 26.3.1 ')).searchParams.get('v'), '26.3.1')
    const url = new URL(modrinthModsUrl('26.3&l=neoforge'))
    assert.deepEqual([...url.searchParams], [['v', '26.3&l=neoforge'], ['g', 'categories:fabric']])
})

test('Modrinth download results report the folder and refresh the installed mod list', async t => {
    const { controller, getMods } = openMods(t)
    await controller.handleModrinthDownloadStatus({
        status: 'installed', folder: 'shaderpacks', message: 'Example.zip 파일을 shaderpacks 폴더에 추가했습니다.'
    })
    assert.equal(getMods.mock.callCount(), 0)
    assert.match(document.querySelector('#mods-download-status').textContent, /shaderpacks/)

    await controller.handleModrinthDownloadStatus({
        status: 'installed', folder: 'mods', message: 'Example.jar 파일을 mods 폴더에 추가했습니다.'
    })
    assert.equal(getMods.mock.callCount(), 1)
    assert.equal(document.querySelectorAll('.mod-row').length, 3)
    assert.match(document.querySelector('#mods-download-status').textContent, /Example\.jar/)
})

test('toggles apply the backend result, prevent overlapping writes and reject required or running changes', async t => {
    const { state, controller, setModEnabled } = openMods(t)
    await controller.refreshMods()
    await controller.toggleMod('core.jar')
    assert.equal(setModEnabled.mock.callCount(), 0)
    state.minecraftProcessId = 42
    await controller.toggleMod('optional.jar')
    assert.equal(setModEnabled.mock.callCount(), 0)
    state.minecraftProcessId = null
    const result = Promise.withResolvers()
    setModEnabled.mock.mockImplementation(() => result.promise)
    const pending = controller.toggleMod('optional.jar')
    await controller.toggleMod('optional.jar')
    assert.equal(setModEnabled.mock.callCount(), 1)
    assert.deepEqual(setModEnabled.mock.calls[0].arguments, ['optional.jar', false])
    assert.equal(document.querySelector('[data-mod-file="optional.jar"]').disabled, true)
    result.resolve({ mods: fixtureMods.map(mod => ({ ...mod, enabled: mod.fileName === 'optional.jar' ? false : mod.enabled })), canModify: true })
    await pending
    assert.equal(state.pendingAction, null)
    assert.equal(document.querySelector('[data-mod-file="optional.jar"]').getAttribute('aria-checked'), 'false')
    assert.match(document.querySelector('[role="status"]').textContent, /비활성화했습니다/)
})

test('disabling a mod others need lists their names and waits for confirmation', async t => {
    const { state, controller, setModEnabled, showOverlay } = openMods(t)
    await controller.refreshMods()
    state.mods[1].dependents = ['지도', '<b>메뉴</b>']
    await controller.toggleMod('optional.jar')
    assert.equal(setModEnabled.mock.callCount(), 0)
    assert.equal(state.pendingAction, null)
    const overlay = showOverlay.mock.calls[0].arguments[0]
    const dialog = document.createElement('div')
    dialog.append(overlay.body, overlay.actions)
    assert.match(dialog.querySelector('p').textContent, /선택 모드.*2개/)
    assert.deepEqual([...dialog.querySelectorAll('li')].map(node => node.textContent), ['지도', '<b>메뉴</b>'])
    assert.notEqual(dialog.querySelector('[data-cancel-mod-disable]'), null)
    assert.equal(dialog.querySelector('[data-confirm-mod-disable]').dataset.confirmModDisable, 'optional.jar')
    await controller.toggleMod('optional.jar', { confirmed: true })
    assert.deepEqual(setModEnabled.mock.calls[0].arguments, ['optional.jar', false])
    await controller.toggleMod('optional.jar')
    assert.equal(showOverlay.mock.callCount(), 1)
    assert.deepEqual(setModEnabled.mock.calls[1].arguments, ['optional.jar', true])
})

test('failed changes keep the existing list and display backend errors as text', async t => {
    const { state, controller, setModEnabled } = openMods(t)
    await controller.refreshMods()
    setModEnabled.mock.mockImplementation(async () => { throw { message: '<img src=x onerror=alert(1)>' } })
    await controller.toggleMod('optional.jar')
    assert.equal(state.mods[1].enabled, true)
    assert.equal(document.querySelector('[role="alert"]').textContent, '<img src=x onerror=alert(1)>')
    assert.equal(document.querySelector('.mods-feedback img'), null)
    assert.equal(state.pendingAction, null)
})

test('refresh recovers folder additions and ignores a superseded response', async t => {
    const { state, controller, getMods } = openMods(t)
    const old = Promise.withResolvers()
    getMods.mock.mockImplementationOnce(() => old.promise)
    const pending = controller.refreshMods()
    await controller.refreshMods()
    old.resolve({ mods: [], canModify: false })
    await pending
    assert.equal(state.mods.length, 3)
    assert.equal(state.modsCanModify, true)
    assert.equal(state.modsLoading, false)
})

test('status filters combine with search and explain an empty result', async t => {
    const { state, controller, render } = openMods(t)
    await controller.refreshMods()
    const files = () => [...document.querySelectorAll('[data-mod-file]')].map(node => node.dataset.modFile)
    const counts = [...document.querySelectorAll('.mods-filter__count')].map(node => node.textContent)
    assert.deepEqual(counts, ['3', '2', '1', '1'])
    assert.equal(document.querySelector('#mods-clear-filters-button'), null)
    state.modFilter = 'enabled'
    render()
    assert.deepEqual(files(), ['core.jar', 'optional.jar'])
    assert.equal(document.querySelector('[data-mod-filter="enabled"]').getAttribute('aria-pressed'), 'true')
    state.modFilter = 'local'
    render()
    assert.deepEqual(files(), ['local.jar'])
    state.modSearch = 'optional'
    render()
    assert.deepEqual(files(), [])
    assert.notEqual(document.querySelector('#mods-clear-filters-button'), null)
})

test('a toggle during a background refresh applies and discards the older list', async t => {
    const { state, controller, getMods, setModEnabled } = openMods(t)
    await controller.refreshMods()
    const stale = Promise.withResolvers()
    getMods.mock.mockImplementationOnce(() => stale.promise)
    const refresh = controller.refreshMods()
    assert.equal(document.querySelector('[data-mod-file="optional.jar"]').disabled, false)
    await controller.toggleMod('optional.jar')
    stale.resolve({ mods: fixtureMods, canModify: true })
    await refresh
    assert.equal(setModEnabled.mock.callCount(), 1)
    assert.equal(state.mods[1].enabled, false)
    assert.equal(state.modsLoading, false)
})

test('policy failures disable stale switches and offer an inline retry', async t => {
    const { controller, getMods } = openMods(t)
    await controller.refreshMods()
    getMods.mock.mockImplementation(async () => { throw new Error('서명 검증 실패') })
    await controller.refreshMods()
    assert.equal(document.querySelector('[data-mod-file="optional.jar"]').disabled, true)
    assert.equal(document.querySelector('#mods-refresh-button').disabled, false)
    assert.match(document.querySelector('[role="alert"]').textContent, /서명 검증 실패/)
})

test('administrator policy survives manifest generation and invalid boolean values fail closed', () => {
    const source = { targetPath: 'mods/example.jar', kind: 'mod', size: 12, sha256: 'abc' }
    assert.equal(modManifestEntry(source).required, true)
    assert.equal(modManifestEntry({ ...source, required: true }).required, true)
    assert.equal(modManifestEntry({ ...source, required: false }).required, false)
    assert.equal(requiredModPolicy(undefined, false), false)
    for(const required of ['false', 0, null]){
        assert.throws(() => modManifestEntry({ ...source, required }), /boolean/)
    }
})

test('mod rows show icons and developer credits, keep toggles separate, and reject unsafe source links', async t => {
    const { state, controller, render } = openMods(t)
    await controller.refreshMods()
    Object.assign(state.mods[1], {
        authors: ['Developer A', '<Developer B>'],
        icon: 'data:image/png;base64,iVBORw0KGgo=',
        projectUrl: 'https://modrinth.com/mod/example'
    })
    state.mods[2].projectUrl = 'javascript:alert(1)'
    state.mods[2].icon = 'https://untrusted.invalid/tracker.png'
    render()
    const row = document.querySelector('[data-mod-file="optional.jar"]').closest('.mod-row')
    assert.match(row.querySelector('.mod-row__file').textContent, /Developer A, <Developer B>/)
    assert.doesNotMatch(row.querySelector('.mod-row__file').textContent, /optional\.jar/)
    assert.equal(row.querySelector('.mod-row__link').dataset.externalUrl, 'https://modrinth.com/mod/example')
    assert.equal(row.querySelector('.mod-row__link').contains(row.querySelector('[role="switch"]')), false)
    assert.equal(row.querySelector('img').getAttribute('src'), 'data:image/png;base64,iVBORw0KGgo=')
    assert.equal(row.querySelector('.mod-row__file').children.length, 0)
    const local = document.querySelector('[data-mod-file="local.jar"]').closest('.mod-row')
    assert.equal(local.querySelector('.mod-row__link'), null)
    assert.equal(local.querySelector('img').getAttribute('src'), './assets/mods.svg')
    assert.match(local.textContent, /개발자 정보 없음/)
    state.modSearch = 'Developer A'
    render()
    assert.equal(document.querySelectorAll('.mod-row').length, 1)
    assert.equal(document.querySelector('[data-mod-file]').dataset.modFile, 'optional.jar')
})

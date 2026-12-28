import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'

test('Escape returns to the main menu after open menus, search text and unsaved edits are handled', async t => {
    const html = await readFile(new URL('../src/landing.html', import.meta.url), 'utf8')
    const dom = new JSDOM(html)
    const { window } = dom
    Object.assign(globalThis, { window, document: window.document, Node: window.Node, requestAnimationFrame: callback => callback() })
    t.after(() => {
        window.close()
        for(const name of ['window', 'document', 'Node', 'requestAnimationFrame']){
            delete globalThis[name]
        }
    })
    window.matchMedia = () => ({ matches: true })
    window.HTMLDialogElement.prototype.showModal = function showModal(){
        this.open = true
    }
    window.HTMLDialogElement.prototype.close = function close(){
        this.open = false
    }
    window.__TAURI_INTERNALS__ = {
        transformCallback: () => 1,
        async invoke(command){
            switch(command){
            case 'get_bootstrap':
                return {
                    serverManifest: { name: 'Test', java: { minimumRamMb: 4096, recommendedRamMb: 8192 } },
                    authSummary: { signedIn: true },
                    preflight: { blockingCount: 0 },
                    userConfig: { settings: { maxRamMb: 8192, gameResolution: 'default', extraJvmArgs: [], extraGameArgs: [] } }
                }
            case 'get_window_state': return { maximized: false }
            case 'get_installed_mods': return { mods: [] }
            default: return null
            }
        }
    }
    await import('../src/app/main.js')
    await new Promise(resolve => setImmediate(resolve))

    const query = selector => document.querySelector(selector)
    const onMenu = () => query('#landing-login-button') != null
    const open = view => query(`[data-nav-target="${view}"]`).click()
    const press = (target = document.body, init = {}) => {
        const event = new window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true, ...init })
        target.dispatchEvent(event)
        return event
    }

    for(const view of ['settings', 'mods', 'notices', 'developer']){
        open(view)
        assert.equal(onMenu(), false)
        press(document.body, { repeat: true })
        assert.equal(onMenu(), false)
        press()
        assert.equal(onMenu(), true, `${view} returns to the menu`)
    }

    open('mods')
    const search = query('#mods-search-input')
    search.value = 'sodium'
    press(search)
    assert.equal(onMenu(), false)
    search.value = ''
    press(search)
    assert.equal(onMenu(), true)

    open('settings')
    const trigger = query('.custom-select__trigger')
    trigger.click()
    press(trigger)
    assert.equal(query('.custom-select__menu').hidden, true)
    assert.equal(onMenu(), false)
    query('#account-context-menu').hidden = false
    press()
    assert.equal(query('#account-context-menu').hidden, true)
    assert.equal(onMenu(), false)

    query('[data-memory-step="1"]').click()
    assert.equal(press().defaultPrevented, true)
    assert.equal(query('#overlay').open, true)
    press()
    assert.equal(onMenu(), false)
    query('[data-discard-settings]').click()
    assert.equal(onMenu(), true)
})

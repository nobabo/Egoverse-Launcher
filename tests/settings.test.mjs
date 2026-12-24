import assert from 'node:assert/strict'
import { test } from 'node:test'
import { JSDOM } from 'jsdom'
import { createInitialState } from '../src/app/state.js'
import { createSettingController } from '../src/controllers/settings.js'
import { hasUnsavedSettings } from '../src/services/settings-form.js'
import { renderSettingsView } from '../src/views/settings.js'

function openSettings(t, settings = { maxRamMb: 8192, gameResolution: 'default', extraJvmArgs: [], extraGameArgs: [] }){
    const dom = new JSDOM()
    Object.assign(globalThis, { window: dom.window, document: dom.window.document, Node: dom.window.Node })
    t.after(() => {
        dom.window.close()
        delete globalThis.window
        delete globalThis.document
        delete globalThis.Node
    })
    const state = createInitialState()
    state.activeView = 'settings'
    state.bootstrap = {
        serverManifest: { java: { minimumRamMb: 4096, recommendedRamMb: 8192 } },
        userConfig: { settings }
    }
    const render = () => document.body.replaceChildren(renderSettingsView(state))
    const saveSettings = t.mock.fn(async patch => ({ ok: true, bootstrap: { ...state.bootstrap, userConfig: { settings: patch } } }))
    window.egoverseLauncher = { saveSettings }
    const controller = createSettingController({
        state,
        refreshBootstrap: async bootstrap => {
            state.bootstrap = bootstrap
            render()
        },
        dismissOverlay(){},
        showOverlay(){}
    })
    render()
    const byId = id => document.getElementById(id)
    return { state, render, controller, saveSettings, byId }
}

test('memory controls stay in sync, respect the minimum and enable saving only for real changes', t => {
    const { state, controller, byId } = openSettings(t)
    const input = byId('memory-allocation-input')
    const slider = byId('memory-allocation-slider')
    assert.equal(input.value, '8')
    assert.equal(slider.value, '8')
    assert.equal(byId('settings-save-button').disabled, true)

    controller.stepMemory(1)
    assert.equal(input.value, '9')
    assert.equal(slider.value, '9')
    assert.equal(byId('settings-save-button').disabled, false)

    slider.value = '4'
    controller.handleSettingsInput(slider)
    controller.stepMemory(-1)
    assert.equal(input.value, '4')

    input.value = '64'
    controller.handleSettingsInput(input)
    assert.equal(slider.value, '32')
    assert.equal(input.value, '64')

    input.value = '8'
    controller.handleSettingsInput(input)
    assert.equal(hasUnsavedSettings(state), false)
    assert.equal(byId('settings-save-button').disabled, true)
})

test('unsaved edits survive a re-render and are cleared after saving', async t => {
    const { state, render, controller, saveSettings, byId } = openSettings(t)
    byId('extra-jvm-args-input').value = ' -Da=1 \n\n-Db=2'
    byId('game-resolution-select').value = '1920x1080'
    controller.handleSettingsInput(byId('extra-jvm-args-input'))
    render()
    assert.equal(byId('extra-jvm-args-input').value, ' -Da=1 \n\n-Db=2')
    assert.equal(byId('game-resolution-select').value, '1920x1080')
    assert.equal(hasUnsavedSettings(state), true)

    await controller.handleSaveSettings()
    assert.deepEqual(saveSettings.mock.calls[0].arguments[0], {
        maxRamMb: 8192,
        gameResolution: '1920x1080',
        extraJvmArgs: ['-Da=1', '-Db=2'],
        extraGameArgs: []
    })
    assert.equal(state.settingsDraft, null)
    assert.equal(hasUnsavedSettings(state), false)
})

test('a failed save keeps the edits', async t => {
    const { state, controller, saveSettings } = openSettings(t)
    saveSettings.mock.mockImplementation(async () => { throw new Error('저장 실패') })
    controller.stepMemory(1)
    await controller.handleSaveSettings()
    assert.equal(state.settingsDraft.memoryAllocation, '9')
    assert.equal(hasUnsavedSettings(state), true)
})

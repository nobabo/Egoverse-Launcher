import { el, fragment } from '../components/dom.js'
import {
    DEFAULT_GAME_RESOLUTION,
    DEFAULT_RAM_GB,
    hasUnsavedSettings,
    memorySliderRange,
    parseArgumentLines
} from '../services/settings-form.js'
import { settingsStatusText } from '../views/settings.js'

function overlayParagraph(text) {
    return el('p', { text: text ?? '' })
}

function overlayListItem(title, message) {
    return el('li', {}, el('strong', { text: title }), el('br'), document.createTextNode(String(message ?? '')))
}

function overlayList(...items) {
    return el('ul', { className: 'overlay-list' }, items.filter(Boolean))
}

function buildUnsafeSettingsOverlayBody(warnings) {
    return fragment(
        overlayParagraph('해당 항목은 보안 취약점 또는 세션 변조 위험으로 인해 권고되지 않습니다. 저장하시겠습니까?'),
        overlayList(...warnings.map((warning) => overlayListItem('보안 경고', warning)))
    )
}

export function createSettingController({ state, refreshBootstrap, dismissOverlay, showOverlay, onAfterSave }) {
    async function persistSettingsPatch(patch, options = {}) {
        if (state.settingsSavePending) {
            return false
        }
        state.settingsSavePending = true
        const buttons = [
            ...document.querySelectorAll(
                '[form="settings-form"], #settings-reset-button, [data-confirm-save-settings], [data-confirm-reset-settings]'
            )
        ]
        const disabledStates = buttons.map((button) => button.disabled)
        buttons.forEach((button) => {
            button.disabled = true
        })
        try {
            const { successTitle = '저장 완료', successMessage = '설정을 저장했습니다.', ...saveOptions } = options
            const result = await window.egoverseLauncher.saveSettings(patch, saveOptions)
            if (result.requiresConfirmation) {
                promptUnsafeSettingsSave(patch, result.warnings ?? [])
                return false
            }
            if (result.ok !== true || result.bootstrap == null) {
                throw new Error(result.message ?? '설정을 저장하지 못했습니다.')
            }
            state.settingsDraft = null
            await refreshBootstrap(result.bootstrap)
            state.pendingSettingsPatch = null
            onAfterSave?.()
            showOverlay({ title: successTitle, body: overlayParagraph(successMessage) })
            return true
        } catch (error) {
            showOverlay({
                title: '설정 저장 실패',
                body: overlayParagraph(error?.message ?? '설정을 저장하지 못했습니다. 다시 시도해 주세요.')
            })
            return false
        } finally {
            state.settingsSavePending = false
            buttons.forEach((button, index) => {
                button.disabled = disabledStates[index]
            })
        }
    }

    function promptUnsafeSettingsSave(patch, warnings) {
        state.pendingSettingsPatch = { ...patch }
        showOverlay({
            title: '비권장 설정',
            body: buildUnsafeSettingsOverlayBody(warnings),
            actions: fragment(
                el('button', {
                    className: 'secondary-button overlay-cancel-button',
                    text: '취소',
                    dataset: { cancelSaveSettings: 'true' },
                    attrs: { type: 'button' }
                }),
                el('button', {
                    className: 'secondary-button overlay-confirm-button',
                    text: '저장',
                    dataset: { confirmSaveSettings: 'true' },
                    attrs: { type: 'button' }
                })
            )
        })
    }

    async function handleSaveSettings(event) {
        event?.preventDefault()
        if (document.getElementById('settings-form')?.reportValidity() === false) {
            return
        }

        const patch = {}
        const dataDirectoryInput = document.getElementById('data-directory-input')
        const memoryAllocationInput = document.getElementById('memory-allocation-input')
        const gameResolutionSelect = document.getElementById('game-resolution-select')
        const extraJvmArgsInput = document.getElementById('extra-jvm-args-input')
        const extraGameArgsInput = document.getElementById('extra-game-args-input')
        const allowPrereleaseInput = document.getElementById('allow-prerelease-input')

        if (dataDirectoryInput != null) {
            patch.dataDirectory = dataDirectoryInput.value.trim()
        }

        if (memoryAllocationInput != null) {
            const parsedValue = Number.parseInt(memoryAllocationInput.value, 10)

            if (Number.isFinite(parsedValue) && parsedValue > 0) {
                patch.maxRamMb = parsedValue * 1024
            }
        }

        if (gameResolutionSelect != null) {
            patch.gameResolution = gameResolutionSelect.value
        }

        if (extraJvmArgsInput != null) {
            patch.extraJvmArgs = parseArgumentLines(extraJvmArgsInput.value)
        }

        if (extraGameArgsInput != null) {
            patch.extraGameArgs = parseArgumentLines(extraGameArgsInput.value)
        }

        if (allowPrereleaseInput != null) {
            patch.allowPrerelease = allowPrereleaseInput.checked
        }

        await persistSettingsPatch(patch)
    }

    function syncMemoryControls(source) {
        const input = document.getElementById('memory-allocation-input')
        const slider = document.getElementById('memory-allocation-slider')
        if (input == null || slider == null) {
            return
        }
        if (source === slider) {
            input.value = slider.value
        }
        const range = memorySliderRange(state.bootstrap, input.value)
        if (source !== slider) {
            slider.value = String(range.value)
        }
        slider.parentElement.style.setProperty('--memory-fill', String(range.fill))
    }

    // Edits update the page in place; the draft keeps them through unrelated renders.
    function handleSettingsInput(source) {
        syncMemoryControls(source)
        state.settingsDraft = {
            memoryAllocation: document.getElementById('memory-allocation-input').value,
            gameResolution: document.getElementById('game-resolution-select').value,
            extraJvmArgs: document.getElementById('extra-jvm-args-input').value,
            extraGameArgs: document.getElementById('extra-game-args-input').value
        }
        const dirty = hasUnsavedSettings(state)
        document.getElementById('settings-actions').classList.toggle('settings-actions--dirty', dirty)
        document.getElementById('settings-status').textContent = settingsStatusText(dirty)
        document.getElementById('settings-save-button').disabled = !dirty || state.settingsSavePending
    }

    function stepMemory(step) {
        const input = document.getElementById('memory-allocation-input')
        if (step > 0) {
            input.stepUp()
        } else {
            input.stepDown()
        }
        handleSettingsInput(input)
    }

    function promptUnsavedSettings() {
        showOverlay({
            title: '저장하지 않은 설정',
            body: overlayParagraph('변경한 설정을 저장하고 나갈까요?'),
            actions: fragment(
                el('button', {
                    className: 'secondary-button',
                    text: '저장하지 않고 나가기',
                    dataset: { discardSettings: 'true' },
                    attrs: { type: 'button' }
                }),
                el('button', {
                    className: 'primary-button',
                    text: '저장',
                    dataset: { saveUnsavedSettings: 'true' },
                    attrs: { type: 'button' }
                })
            )
        })
    }

    async function handleResetSettings() {
        const recommendedRamMb = state.bootstrap.serverManifest?.java?.recommendedRamMb ?? DEFAULT_RAM_GB * 1024
        await persistSettingsPatch(
            {
                allowPrerelease: false,
                maxRamMb: recommendedRamMb,
                gameResolution: DEFAULT_GAME_RESOLUTION,
                extraJvmArgs: [],
                extraGameArgs: []
            },
            {
                successTitle: '초기화 완료',
                successMessage: '환경 설정을 초기화하였습니다.'
            }
        )
    }

    function promptResetSettings() {
        showOverlay({
            title: '설정 초기화',
            body: overlayParagraph('모든 설정을 기본값으로 되돌립니다.'),
            actions: el('button', {
                className: 'secondary-button overlay-confirm-button',
                text: '확인',
                dataset: { confirmResetSettings: 'true' },
                attrs: { type: 'button' }
            })
        })
    }

    async function handleSelectDataDirectory() {
        const dataDirectoryInput = document.getElementById('data-directory-input')

        if (dataDirectoryInput == null) {
            return
        }

        const result = await window.egoverseLauncher.selectDataDirectory(dataDirectoryInput.value)

        if (result == null || result.canceled || typeof result.path !== 'string') {
            return
        }

        dataDirectoryInput.value = result.path
    }

    async function handleManagedDirectoryClick(event) {
        const kind = event.currentTarget?.dataset?.managedDirectory

        if (typeof kind !== 'string' || kind.length === 0) {
            return
        }

        try {
            await window.egoverseLauncher.openManagedDirectory(kind)
        } catch (error) {
            showOverlay({
                title: '폴더 열기 실패',
                body: overlayParagraph(error.message)
            })
        }
    }

    async function confirmPendingSettingsSave() {
        const patch = state.pendingSettingsPatch

        if (patch != null) {
            await persistSettingsPatch(patch, { unsafeAcknowledged: true })
        }
    }

    return {
        confirmPendingSettingsSave,
        handleManagedDirectoryClick,
        handleResetSettings,
        handleSaveSettings,
        handleSettingsInput,
        handleSelectDataDirectory,
        promptResetSettings,
        promptUnsavedSettings,
        stepMemory,
        cancelPendingSettingsSave: dismissOverlay
    }
}

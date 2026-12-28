import { el, fragment } from '../components/dom.js'

export function createModsController({ state, render, showOverlay }){
    function applyCatalog(result){
        state.mods = result.mods
        state.modsCanModify = result.canModify === true
    }

    async function refreshMods(){
        if(state.pendingAction != null){
            return
        }
        const requestId = ++state.modsRequestId
        state.modsLoading = true
        state.modsError = null
        render()
        try {
            const result = await window.egoverseLauncher.getMods()
            if(requestId === state.modsRequestId){
                applyCatalog(result)
            }
        } catch (error) {
            if(requestId === state.modsRequestId){
                state.modsError = error?.message ?? String(error)
                state.modsCanModify = false
            }
        } finally {
            if(requestId === state.modsRequestId){
                state.modsLoading = false
                render()
            }
        }
    }

    function confirmDisable(mod){
        showOverlay({
            title: '다른 모드에 필요한 모드입니다',
            body: fragment(
                el('p', { text: `${mod.name} 모드를 끄면 아래 모드 ${mod.dependents.length}개가 작동하지 않아 게임이 실행되지 않을 수 있습니다.` }),
                el('ul', { className: 'overlay-list overlay-list--scroll' }, mod.dependents.map(name => el('li', { text: name })))
            ),
            actions: fragment(
                el('button', {
                    className: 'secondary-button', text: '취소',
                    dataset: { cancelModDisable: 'true' }, attrs: { type: 'button' }
                }),
                el('button', {
                    className: 'primary-button', text: '그래도 비활성화',
                    dataset: { confirmModDisable: mod.fileName }, attrs: { type: 'button' }
                })
            )
        })
    }

    async function toggleMod(fileName, { confirmed = false } = {}){
        const mod = state.mods?.find(item => item.fileName === fileName)
        if(mod == null || mod.required || !state.modsCanModify || state.minecraftProcessId != null
            || state.pendingAction != null){
            return
        }
        if(mod.enabled && !confirmed && mod.dependents?.length > 0){
            confirmDisable(mod)
            return
        }
        // Discard any list request started before this mutation, such as the refresh on window focus.
        ++state.modsRequestId
        state.modsLoading = false
        state.pendingAction = 'mod-toggle'
        state.modPendingFile = fileName
        state.modsError = null
        state.modsNotice = ''
        render()
        try {
            const result = await window.egoverseLauncher.setModEnabled(fileName, !mod.enabled)
            applyCatalog(result)
            state.modsNotice = `${mod.name} 모드를 ${mod.enabled ? '비활성화' : '활성화'}했습니다.`
        } catch (error) {
            state.modsError = error?.message ?? String(error)
        } finally {
            state.pendingAction = null
            state.modPendingFile = null
            render()
        }
    }

    async function handleModrinthDownloadStatus(download){
        state.modrinthDownload = download
        if(state.activeView !== 'mods'){
            return
        }
        if(download.status === 'installed' && download.folder === 'mods' && state.pendingAction == null){
            await refreshMods()
        } else {
            render()
        }
    }

    return { refreshMods, toggleMod, handleModrinthDownloadStatus }
}

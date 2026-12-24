export function createModsController({ state, render }){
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

    async function toggleMod(fileName){
        const mod = state.mods?.find(item => item.fileName === fileName)
        if(mod == null || mod.required || !state.modsCanModify || state.minecraftProcessId != null
            || state.pendingAction != null){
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

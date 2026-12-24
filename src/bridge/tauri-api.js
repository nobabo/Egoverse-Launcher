import { invoke } from '../vendor/tauri/core.js'
import { listen } from '../vendor/tauri/event.js'

function onTauriEvent(eventName, callback){
    let unlisten = null
    let disposed = false

    listen(eventName, event => {
        callback(event.payload)
    }).then(value => {
        if(disposed){
            value()
            return
        }
        unlisten = value
    })

    return () => {
        disposed = true
        if(unlisten != null){
            unlisten()
            unlisten = null
        }
    }
}

export function createLauncherBridge(){
    return {
        getInitialView(){
            return ''
        },
        getOverlayDemo(){
            return ''
        },
        getBootstrap(){
            return invoke('get_bootstrap')
        },
        signIn(){
            return invoke('sign_in')
        },
        cancelSignIn(){
            return invoke('cancel_sign_in')
        },
        signOut(profileId = null){
            return invoke('sign_out', { profileId })
        },
        selectAccount(profileId){
            return invoke('select_account', { profileId })
        },
        selectDataDirectory(currentPath){
            return invoke('select_data_directory', { currentPath })
        },
        openManagedDirectory(kind){
            return invoke('open_managed_directory', { kind })
        },
        getMods(){
            return invoke('get_mods')
        },
        setModEnabled(fileName, enabled){
            return invoke('set_mod_enabled', { fileName, enabled })
        },
        openModrinth(url){
            return invoke('open_modrinth', { url })
        },
        onModrinthDownloadStatus(callback){
            return listen('mods:download-status', event => callback(event.payload))
        },
        saveSettings(patch, options = {}){
            return invoke('save_settings', {
                patch,
                unsafeAcknowledged: options.unsafeAcknowledged === true
            })
        },
        launch(){
            return invoke('launch')
        },
        getMinecraftLaunchState(){
            return invoke('get_minecraft_launch_state')
        },
        terminateMinecraft(){
            return invoke('terminate_minecraft')
        },
        onLaunchStateChanged(callback){
            return listen('launcher:launch-state-changed', event => callback(event.payload))
        },
        openExternal(url){
            return invoke('open_external', { url })
        },
        openNoticeMedia(mediaType, url, label){
            return invoke('open_notice_media', { mediaType, url, label })
        },
        getWindowState(){
            return invoke('get_window_state')
        },
        minimizeWindow(){
            return invoke('minimize_window')
        },
        toggleMaximizeWindow(){
            return invoke('toggle_maximize_window')
        },
        closeWindow(){
            return invoke('close_window')
        },
        onWindowStateChanged(callback){
            return onTauriEvent('window:state-changed', callback)
        }
    }
}

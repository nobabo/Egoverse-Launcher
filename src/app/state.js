import { DEFAULT_NOTICE_FEED } from '../services/notices.js'

export function createInitialState(){
    return {
        activeView: 'landing',
        bootstrap: null,
        backgroundImageUrl: null,
        noticeFeedId: DEFAULT_NOTICE_FEED,
        noticeFeeds: {},
        mods: null,
        modsLoading: false,
        modsError: null,
        modsNotice: '',
        modrinthDownload: null,
        modsRequestId: 0,
        modsCanModify: false,
        modPendingFile: null,
        modSearch: '',
        minecraftProcessId: null,
        launchProgress: null,
        launchTransitionId: null,
        pendingAction: null,
        pendingSettingsPatch: null,
        settingsSavePending: false,
        windowState: {
            maximized: false
        }
    }
}

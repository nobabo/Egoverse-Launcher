import { createLauncherBridge } from '../bridge/tauri-api.js'
import { hideOverlay, showOverlay } from '../components/overlay.js'
import { el } from '../components/dom.js'
import { buildAccountAvatar } from '../components/account-avatar.js'
import { buildLaunchProgress, updateLaunchProgress } from '../components/launch-progress.js'
import { buildLaunchTransition, shouldHoldLaunchTransitionWave2, syncLaunchTransition } from '../components/launch-transition.js'
import { bindSettingsSelectEvents } from '../components/settings-select.js'
import { createLauncherController } from '../controllers/launcher.js'
import { createSettingController } from '../controllers/settings.js'
import { createModsController } from '../controllers/mods.js'
import { NOTICE_FEEDS, NOTICE_REFRESH_INTERVAL_MS, refreshNoticeCards as refreshNoticeCardsForState } from '../services/notices.js'
import { hasUnsavedSettings } from '../services/settings-form.js'
import { createInitialState } from './state.js'
import { views } from './views.js'
import { getLandingLaunchProgress } from '../views/landing.js'

window.egoverseLauncher = createLauncherBridge()

const state = createInitialState()
const launchTransition = buildLaunchTransition()
const launchProgress = buildLaunchProgress(null)
document.querySelector('.page-content').append(launchTransition, launchProgress)

const PAGE_SCROLL_MULTIPLIER = 5
let mountedViewName = null
let renderedAccountStackSignature = null
const launcherController = createLauncherController({
    state,
    render,
    handleSignIn,
    dismissOverlay,
    showOverlay,
    hideOverlay
})
const settingController = createSettingController({
    state,
    refreshBootstrap,
    dismissOverlay,
    showOverlay,
    onAfterSave: navigateToLanding
})
const modsController = createModsController({ state, render })

let noticeRefreshTimer

async function refreshNoticeCards(force = false){
    window.clearTimeout(noticeRefreshTimer)
    if(document.hidden || state.activeView !== 'notices'){
        return
    }
    await refreshNoticeCardsForState(state, { render, force })
    const feed = state.noticeFeeds[state.noticeFeedId]
    if(!document.hidden && state.activeView === 'notices' && feed?.requestUrl && !feed.loading){
        window.clearTimeout(noticeRefreshTimer)
        const delay = feed.failed ? NOTICE_REFRESH_INTERVAL_MS : Math.max(0, Math.ceil(feed.expiresAt - performance.now()))
        noticeRefreshTimer = window.setTimeout(refreshNoticeCards, delay)
    }
}

function getOverlayDemo(){
    return window.egoverseLauncher.getOverlayDemo?.() ?? ''
}

function getInitialView(){
    const preloadInitialView = window.egoverseLauncher.getInitialView?.()

    if(Object.hasOwn(views, preloadInitialView)){
        return preloadInitialView
    }

    const params = new URLSearchParams(window.location.search)
    const requestedView = params.get('view')

    if(Object.hasOwn(views, requestedView)){
        return requestedView
    }

    return 'landing'
}

function getStatusMeta(){
    const { authSummary, preflight, fatalError } = state.bootstrap

    if(fatalError != null){
        return {
            tone: 'error',
            label: '확인 필요'
        }
    }

    if(!authSummary.signedIn){
        return {
            tone: 'warning',
            label: '계정 연결 필요'
        }
    }

    if(preflight.blockingCount > 0){
        return {
            tone: 'warning',
            label: '실행 준비 필요'
        }
    }

    return {
        tone: 'success',
        label: '실행 가능'
    }
}

function renderStatusCard(){
    const statusCard = document.getElementById('status-card')

    if(statusCard == null){
        return
    }

    const statusMeta = getStatusMeta()

    statusCard.className = `status-pill ${statusMeta.tone}`
    statusCard.setAttribute('aria-label', statusMeta.tone === 'success' ? `${statusMeta.label} 상태` : statusMeta.label)
    statusCard.setAttribute('title', statusMeta.label)
    statusCard.replaceChildren(
        el('span', { className: 'status-dot', attrs: { 'aria-hidden': 'true' } }),
        el('span', { className: 'status-text', text: statusMeta.label })
    )
}

function renderWindowControls(){
    const maximizeButton = document.getElementById('window-maximize-button')

    if(maximizeButton == null){
        return
    }

    const isMaximized = state.windowState.maximized
    maximizeButton.textContent = isMaximized ? '❐' : '□'
    maximizeButton.setAttribute('aria-label', isMaximized ? '원래 크기로' : '최대화')
    maximizeButton.setAttribute('title', isMaximized ? '원래 크기로' : '최대화')
}

function bindAcceleratedPageScroll(){
    const pageContent = document.querySelector('.page-content')

    if(pageContent == null || pageContent.dataset.acceleratedScrollBound === 'true'){
        return
    }

    pageContent.dataset.acceleratedScrollBound = 'true'
    pageContent.addEventListener('wheel', event => {
        if(!event.cancelable || Math.abs(event.deltaY) <= Math.abs(event.deltaX)){
            return
        }

        const canScroll = pageContent.scrollHeight > pageContent.clientHeight

        if(!canScroll){
            return
        }

        event.preventDefault()
        pageContent.scrollBy({
            top: event.deltaY * PAGE_SCROLL_MULTIPLIER,
            left: 0,
            behavior: 'smooth'
        })
    }, { passive: false })
}

function syncBackgroundImage(){
    const backgroundAssets = state.bootstrap?.backgroundAssets ?? []

    if(backgroundAssets.length === 0){
        state.backgroundImageUrl = null
        return
    }

    if(typeof state.backgroundImageUrl === 'string' && backgroundAssets.includes(state.backgroundImageUrl)){
        return
    }

    state.backgroundImageUrl = backgroundAssets[Math.floor(Math.random() * backgroundAssets.length)]
}

function applyGlobalBackgroundImage(){
    const backgroundUrl = state.backgroundImageUrl
    const normalizedBackgroundUrl = typeof backgroundUrl === 'string'
        ? backgroundUrl.replace(/^\.\//, '/')
        : null
    const escapedBackgroundUrl = normalizedBackgroundUrl?.replace(/"/g, '%22') ?? null

    if(escapedBackgroundUrl == null){
        document.documentElement.style.setProperty('--launcher-background-image', 'none')
        return
    }

    document.documentElement.style.setProperty('--launcher-background-image', `url("${escapedBackgroundUrl}")`)
}

function closeAccountContextMenu(){
    const menu = document.getElementById('account-context-menu')

    if(menu == null){
        return
    }

    menu.hidden = true
    menu.removeAttribute('data-account-profile-id')
    menu.setAttribute('aria-hidden', 'true')
}

function positionAccountContextMenu(menu, left, top){
    const boundedLeft = Math.max(8, Math.min(left, window.innerWidth - menu.offsetWidth - 8))
    const boundedTop = Math.max(8, Math.min(top, window.innerHeight - menu.offsetHeight - 8))
    menu.style.left = `${boundedLeft}px`
    menu.style.top = `${boundedTop}px`
}

function openAccountContextMenu(profileId, clientX, clientY){
    const menu = document.getElementById('account-context-menu')

    if(menu == null){
        return
    }

    menu.dataset.accountProfileId = profileId
    menu.hidden = false
    menu.setAttribute('aria-hidden', 'false')

    positionAccountContextMenu(menu, clientX, clientY)
    menu.querySelector('.account-context-menu__item')?.focus()
}

function renderAccountStack(){
    const stack = document.getElementById('account-stack')
    const auth = state.bootstrap?.authSummary
    const signedIn = auth?.signedIn === true

    if(stack == null){
        return
    }

    const savedAccounts = Array.isArray(state.bootstrap?.authAccounts)
        ? state.bootstrap.authAccounts
        : []
    const accounts = [...savedAccounts]

    if(signedIn && !accounts.some(account => account.profileId === auth.profileId)){
        accounts.unshift(auth)
    }

    accounts.sort((left, right) => {
        if(left.profileId === auth?.profileId){
            return -1
        }
        if(right.profileId === auth?.profileId){
            return 1
        }
        return 0
    })

    const actionPending = state.pendingAction != null
    const signingIn = state.pendingAction === 'sign-in'
    const renderSignature = JSON.stringify({
        activeProfileId: auth?.profileId ?? null,
        actionPending,
        signingIn,
        accounts: accounts.map(account => [account.profileId, account.playerName])
    })

    if(renderedAccountStackSignature === renderSignature && stack.childElementCount > 0){
        return
    }

    const addButtonLabel = signingIn ? 'Microsoft 로그인 취소' : 'Microsoft 계정 추가'
    const addButton = el('button', {
        className: 'account-stack-add',
        attrs: {
            type: 'button',
            'aria-label': addButtonLabel,
            title: addButtonLabel,
            disabled: actionPending && !signingIn ? '' : null
        },
        dataset: { accountAdd: '' }
    }, el('span', {
        className: 'account-stack-add__icon',
        attrs: { 'aria-hidden': 'true' },
        style: { transform: signingIn ? 'rotate(45deg)' : null }
    }))
    const profileItems = accounts.map(account => {
        const isActive = account.profileId === auth.profileId
        const accountLabel = isActive
            ? `${account.playerName} · 현재 계정`
            : `${account.playerName} 계정으로 전환`
        const profileButton = el('button', {
            className: `account-stack-profile-button${isActive ? ' account-stack-profile-button--active' : ''}`,
            attrs: {
                type: 'button',
                'aria-label': accountLabel,
                title: accountLabel,
                disabled: actionPending ? '' : null
            },
            dataset: {
                accountProfileId: account.profileId
            }
        },
            el('span', { className: 'account-stack-profile-avatar', attrs: { 'aria-hidden': 'true' } },
                buildAccountAvatar(account)
            )
        )
        return el('div', {
            className: `account-stack-profile${isActive ? ' account-stack-profile--active' : ''}`
        }, profileButton)
    })
    const profileList = el('div', { className: 'account-stack-profiles' }, ...profileItems)

    stack.classList.toggle('account-stack--empty', accounts.length === 0)
    stack.setAttribute('aria-label', accounts.length === 0 ? 'Minecraft 계정 추가' : `Minecraft 계정 ${accounts.length}개`)
    closeAccountContextMenu()
    stack.replaceChildren(profileList, addButton)
    renderedAccountStackSignature = renderSignature
}

function syncElementState(current, next){
    for(const attribute of [...current.attributes]){
        if(!next.hasAttribute(attribute.name)){
            current.removeAttribute(attribute.name)
        }
    }

    for(const attribute of next.attributes){
        if(current.getAttribute(attribute.name) !== attribute.value){
            current.setAttribute(attribute.name, attribute.value)
        }
    }

    if(current !== document.activeElement && 'value' in current && current.value !== next.value){
        current.value = next.value
    }
    if('checked' in current && current.checked !== next.checked){
        current.checked = next.checked
    }
    if('disabled' in current && current.disabled !== next.disabled){
        current.disabled = next.disabled
    }
}

function patchDomNode(current, next){
    if(current.nodeType !== next.nodeType || current.nodeName !== next.nodeName){
        current.replaceWith(next)
        return next
    }

    if(current.nodeType === Node.TEXT_NODE){
        if(current.nodeValue !== next.nodeValue){
            current.nodeValue = next.nodeValue
        }
        return current
    }

    if(current.hasAttribute('data-account-avatar') || next.hasAttribute('data-account-avatar')){
        if(current.dataset.accountAvatar !== next.dataset.accountAvatar){
            current.replaceWith(next)
            return next
        }
        // Preserve the resolved image and its fallback handlers during unrelated renders.
        return current
    }

    syncElementState(current, next)
    const currentChildren = [...current.childNodes]
    const nextChildren = [...next.childNodes]
    const childCount = Math.max(currentChildren.length, nextChildren.length)

    for(let index = 0; index < childCount; index += 1){
        const currentChild = currentChildren[index]
        const nextChild = nextChildren[index]

        if(currentChild == null){
            current.appendChild(nextChild)
        } else if(nextChild == null){
            currentChild.remove()
        } else {
            patchDomNode(currentChild, nextChild)
        }
    }

    return current
}

function render(){
    if(state.bootstrap == null){
        return
    }
    const renderer = views[state.activeView]
    const viewHost = document.getElementById('view-host')

    syncBackgroundImage()
    applyGlobalBackgroundImage()

    renderStatusCard()
    renderWindowControls()
    renderAccountStack()

    const nextView = renderer(state)

    if(mountedViewName !== state.activeView || viewHost.firstChild == null){
        if(mountedViewName === 'notices'){
            window.clearTimeout(noticeRefreshTimer)
        }
        viewHost.replaceChildren(nextView)
        mountedViewName = state.activeView
    } else {
        patchDomNode(viewHost.firstChild, nextView)
    }

    updateLaunchProgress(launchProgress, state.activeView === 'landing' ? getLandingLaunchProgress(state) : null)
    syncLaunchTransition(launchTransition, state.launchTransitionId, transitionId => {
        if(state.launchTransitionId === transitionId){
            state.launchTransitionId = null
        }
    }, { holdWave2: shouldHoldLaunchTransitionWave2(state) })
}

function renderAccountActions(){
    if(state.activeView === 'landing' || state.activeView === 'login'){
        render()
    } else {
        renderAccountStack()
    }
}

function buildLiquidDemoOverlay(){
    return {
        title: '파도 알림 테스트',
        body: el('p', { text: '한 줄 알림용 파도 프리뷰입니다.' })
    }
}

function overlayParagraph(text){
    return el('p', { text: text ?? '' })
}

function dismissOverlay(){
    state.pendingSettingsPatch = null
    hideOverlay()
}

async function refreshBootstrap(newBootstrap){
    state.bootstrap = newBootstrap
    syncBackgroundImage()
    render()
    if(state.activeView === 'notices'){
        void refreshNoticeCards()
    }
}

async function handleSignIn({ launchAfterSignIn = false } = {}){
    if(state.pendingAction != null){
        return false
    }

    state.pendingAction = 'sign-in'
    renderAccountActions()

    try {
        const result = await window.egoverseLauncher.signIn()

        if(result.ok){
            await refreshBootstrap(result.bootstrap)

            if(!launchAfterSignIn){
                showOverlay({
                    title: '로그인 완료',
                    body: overlayParagraph(`${result.session.playerName} 계정을 저장하였습니다.`)
                })
            }

            return true
        }

        if(result.code === 'AUTH_CANCELLED'){
            await refreshBootstrap(result.bootstrap)
            return false
        }

        showOverlay({
            title: '로그인 불가',
            body: overlayParagraph(result.message)
        })
        return false
    } catch (error) {
        showOverlay({
            title: '로그인 실패',
            body: overlayParagraph(error.message)
        })
        return false
    } finally {
        state.pendingAction = null
        renderAccountActions()
    }
}

async function handleSelectAccount(profileId){
    const normalizedProfileId = typeof profileId === 'string' ? profileId.trim() : ''

    if(normalizedProfileId.length === 0 || state.pendingAction != null){
        return
    }

    if(normalizedProfileId === state.bootstrap?.authSummary?.profileId){
        return
    }

    state.pendingAction = 'select-account'
    renderAccountActions()

    try {
        const result = await window.egoverseLauncher.selectAccount(normalizedProfileId)
        await refreshBootstrap(result.bootstrap)
    } catch (error) {
        showOverlay({
            title: '계정 선택 실패',
            body: overlayParagraph(error.message)
        })
    } finally {
        state.pendingAction = null
        renderAccountActions()
    }
}

async function handleSignOut(profileId = null){
    if(state.pendingAction != null){
        return
    }

    const account = state.bootstrap?.authAccounts?.find(savedAccount => savedAccount.profileId === profileId)
    const playerName = account?.playerName ?? state.bootstrap?.authSummary?.playerName
    closeAccountContextMenu()
    state.pendingAction = 'sign-out'
    renderAccountActions()

    try {
        const result = await window.egoverseLauncher.signOut(profileId)
        await refreshBootstrap(result.bootstrap)
        showOverlay({
            title: '로그아웃',
            body: overlayParagraph(`${playerName ?? '계정'} 로그아웃이 완료되었습니다.`)
        })
    } catch (error) {
        showOverlay({
            title: '로그아웃 실패',
            body: overlayParagraph(error.message)
        })
    } finally {
        state.pendingAction = null
        renderAccountActions()
    }
}

function navigateToLanding(){
    state.settingsDraft = null
    state.activeView = 'landing'
    render()
}

function returnToLanding(){
    if(state.bootstrap == null || state.activeView === 'landing' || state.settingsSavePending){
        return
    }
    if(state.activeView === 'settings' && hasUnsavedSettings(state)){
        settingController.promptUnsavedSettings()
        return
    }
    navigateToLanding()
}

async function handleDelegatedViewClick(event){
    const viewHost = document.getElementById('view-host')
    const target = event.target.closest?.('button, input, [data-external-url], [data-nav-target], [data-managed-directory]')

    if(target == null || !viewHost.contains(target) || target.disabled){
        return
    }

    try {
        const externalTarget = target.closest?.('[data-external-url]')

        if(externalTarget != null){
            const url = externalTarget.dataset.externalUrl

            if(typeof url !== 'string' || url.trim().length === 0){
                return
            }

            externalTarget.disabled = true
            try {
                await window.egoverseLauncher.openExternal(url)
            } finally {
                externalTarget.disabled = false
            }
            return
        }

        const noticeMedia = target.closest?.('[data-notice-media-type]')
        if(noticeMedia != null){
            const { noticeMediaType, noticeMediaUrl, noticeMediaLabel } = noticeMedia.dataset
            await window.egoverseLauncher.openNoticeMedia(noticeMediaType, noticeMediaUrl, noticeMediaLabel)
            return
        }

        if(target.closest?.('.back-to-landing-button') != null){
            returnToLanding()
            return
        }

        const navigationTarget = target.closest?.('[data-nav-target]')?.dataset.navTarget
        if(typeof navigationTarget === 'string'){
            if(Object.hasOwn(views, navigationTarget)){
                state.activeView = navigationTarget
                state.modsNotice = ''
                render()
                if(navigationTarget === 'mods'){
                    await modsController.refreshMods()
                } else if(navigationTarget === 'notices'){
                    await refreshNoticeCards()
                }
            }
            return
        }

        if(state.activeView === 'notices' && Object.hasOwn(NOTICE_FEEDS, target.dataset.noticeFeed)){
            const sameFeed = state.noticeFeedId === target.dataset.noticeFeed
            if(!sameFeed){
                state.noticeFeedId = target.dataset.noticeFeed
                render()
                viewHost.firstElementChild.scrollTop = 0
            }
            await refreshNoticeCards(sameFeed)
            return
        }

        const managedDirectoryButton = target.closest?.('[data-managed-directory]')
        if(managedDirectoryButton != null){
            await settingController.handleManagedDirectoryClick({ currentTarget: managedDirectoryButton })
            return
        }

        if(target.dataset.modFile != null){
            await modsController.toggleMod(target.dataset.modFile)
            return
        }

        if(Object.hasOwn(target.dataset, 'modFilter')){
            state.modFilter = target.dataset.modFilter
            render()
            return
        }

        if(target.dataset.memoryStep != null){
            settingController.stepMemory(Number(target.dataset.memoryStep))
            return
        }

        switch(target.id){
        case 'mods-clear-filters-button': {
            const searchInput = document.getElementById('mods-search-input')
            state.modSearch = ''
            state.modFilter = 'all'
            // A render leaves the focused input's value alone.
            searchInput.value = ''
            render()
            searchInput.focus()
            break
        }
        case 'landing-login-button':
            await launcherController.handleLaunchButtonClick()
            break
        case 'mods-refresh-button':
            await modsController.refreshMods()
            break
        case 'mods-modrinth-button':
            target.disabled = true
            try {
                await window.egoverseLauncher.openModrinth(target.dataset.modrinthUrl)
            } finally {
                target.disabled = false
            }
            break
        case 'sign-in-button':
            await handleSignIn()
            break
        case 'sign-out-button':
            await handleSignOut()
            break
        case 'settings-reset-button':
            settingController.promptResetSettings()
            break
        case 'data-directory-input':
            await settingController.handleSelectDataDirectory()
            break
        default:
            break
        }
    } catch (error) {
        showOverlay({
            title: '작업 실패',
            body: overlayParagraph(error.message)
        })
    }
}

function bindPersistentActions(){
    bindSettingsSelectEvents()
    const viewHost = document.getElementById('view-host')
    const accountStack = document.getElementById('account-stack')
    const accountContextMenu = document.getElementById('account-context-menu')
    accountStack.addEventListener('click', event => {
        const addButton = event.target.closest?.('[data-account-add]')
        if(addButton != null){
            if(state.pendingAction === 'sign-in'){
                void window.egoverseLauncher.cancelSignIn().catch(error => {
                    showOverlay({ title: '로그인 취소 실패', body: overlayParagraph(error.message) })
                })
                return
            }
            void handleSignIn()
            return
        }

        const profileButton = event.target.closest?.('[data-account-profile-id]')
        if(profileButton != null){
            if(event.detail >= 2 && profileButton.classList.contains('account-stack-profile-button--active')){
                event.preventDefault()
                openAccountContextMenu(profileButton.dataset.accountProfileId, event.clientX, event.clientY)
                return
            }

            void handleSelectAccount(profileButton.dataset.accountProfileId)
        }
    })
    accountStack.addEventListener('dblclick', event => {
        const profileButton = event.target.closest?.('[data-account-profile-id]')

        if(profileButton == null || !profileButton.classList.contains('account-stack-profile-button--active')){
            return
        }

        event.preventDefault()
        openAccountContextMenu(profileButton.dataset.accountProfileId, event.clientX, event.clientY)
    })
    accountStack.addEventListener('contextmenu', event => {
        const profileButton = event.target.closest?.('[data-account-profile-id]')

        if(profileButton == null || !profileButton.classList.contains('account-stack-profile-button--active')){
            return
        }

        event.preventDefault()
        openAccountContextMenu(profileButton.dataset.accountProfileId, event.clientX, event.clientY)
    })
    accountContextMenu.addEventListener('click', event => {
        if(event.target.closest?.('#account-context-sign-out') == null){
            return
        }

        void handleSignOut(accountContextMenu.dataset.accountProfileId)
    })
    document.addEventListener('pointerdown', event => {
        if(!accountContextMenu.contains(event.target)){
            closeAccountContextMenu()
        }
    })
    document.addEventListener('keydown', event => {
        if(event.key === 'Escape'){
            closeAccountContextMenu()
        }
    })
    viewHost.addEventListener('click', event => {
        void handleDelegatedViewClick(event)
    })
    viewHost.addEventListener('submit', event => {
        if(event.target.id === 'settings-form'){
            void settingController.handleSaveSettings(event)
        }
    })
    viewHost.addEventListener('input', event => {
        if(event.target.id === 'mods-search-input'){
            state.modSearch = event.target.value
            render()
        } else if(event.target.closest('#settings-form') != null){
            settingController.handleSettingsInput(event.target)
        }
    })
    viewHost.addEventListener('change', event => {
        if(event.target.id === 'game-resolution-select'){
            settingController.handleSettingsInput(event.target)
        }
    })
    // The toggle event does not bubble.
    viewHost.addEventListener('toggle', event => {
        if(event.target.id === 'advanced-settings'){
            state.settingsAdvancedOpen = event.target.open
        }
    }, true)
    window.addEventListener('focus', () => {
        if(state.bootstrap != null){
            void launcherController.refreshMinecraftLaunchState()
        }
        if(state.activeView === 'mods' && state.bootstrap != null && !state.modsLoading){
            void modsController.refreshMods()
        }
    })

    document.getElementById('topbar-home-button').addEventListener('click', returnToLanding)
    document.getElementById('window-minimize-button').onclick = () => {
        window.egoverseLauncher.minimizeWindow()
    }
    document.getElementById('window-maximize-button').onclick = async () => {
        state.windowState = await window.egoverseLauncher.toggleMaximizeWindow()
        renderWindowControls()
    }
    document.getElementById('window-close-button').onclick = () => {
        window.egoverseLauncher.closeWindow()
    }
}

async function initialize(){
    state.activeView = getInitialView()
    bindAcceleratedPageScroll()
    bindPersistentActions()

    window.egoverseLauncher.onWindowStateChanged(nextWindowState => {
        state.windowState = nextWindowState
        renderWindowControls()
    })
    const initialWindowState = state.windowState
    const [bootstrap, windowState] = await Promise.all([
        window.egoverseLauncher.getBootstrap(),
        window.egoverseLauncher.getWindowState(),
        window.egoverseLauncher.onLaunchStateChanged(launcherController.handleLaunchStateChanged),
        window.egoverseLauncher.onModrinthDownloadStatus(modsController.handleModrinthDownloadStatus)
    ])
    await launcherController.refreshMinecraftLaunchState()
    state.bootstrap = bootstrap
    if(state.windowState === initialWindowState){
        state.windowState = windowState
    }
    render()
    if(state.activeView === 'mods'){
        void modsController.refreshMods()
    } else if(state.activeView === 'notices'){
        void refreshNoticeCards()
    }
    document.addEventListener('visibilitychange', () => {
        if(!document.hidden){
            void launcherController.refreshMinecraftLaunchState()
        }
        void refreshNoticeCards()
    })

    if(getOverlayDemo() === 'liquid'){
        showOverlay(buildLiquidDemoOverlay())
        return
    }

    if(state.bootstrap.fatalError != null){
        showOverlay({
            title: '초기화 오류',
            body: overlayParagraph(state.bootstrap.fatalError.message)
        })
    }
}

document.getElementById('overlay-close').addEventListener('click', dismissOverlay)
document.getElementById('overlay').addEventListener('click', async event => {
    const saveConfirmButton = event.target.closest?.('[data-confirm-save-settings]')

    if(saveConfirmButton != null){
        await settingController.confirmPendingSettingsSave()
        return
    }

    const saveCancelButton = event.target.closest?.('[data-cancel-save-settings]')

    if(saveCancelButton != null){
        dismissOverlay()
        return
    }

    if(event.target.closest?.('[data-discard-settings]') != null){
        dismissOverlay()
        navigateToLanding()
        return
    }

    if(event.target.closest?.('[data-save-unsaved-settings]') != null){
        await hideOverlay()
        await settingController.handleSaveSettings()
        return
    }

    const resetConfirmButton = event.target.closest?.('[data-confirm-reset-settings]')

    if(resetConfirmButton != null){
        await settingController.handleResetSettings()
        return
    }

    const terminateCancelButton = event.target.closest?.('[data-cancel-terminate-minecraft]')

    if(terminateCancelButton != null){
        dismissOverlay()
        return
    }

    const terminateConfirmButton = event.target.closest?.('[data-confirm-terminate-minecraft]')

    if(terminateConfirmButton != null){
        await launcherController.handleTerminateMinecraft()
        return
    }

    const clickedBackdrop = event.target.id === 'overlay' || event.target.classList?.contains('overlay-scrim')

    if(clickedBackdrop){
        dismissOverlay()
    }
})
document.getElementById('overlay').addEventListener('cancel', event => {
    event.preventDefault()
    dismissOverlay()
})

initialize()
    .catch(error => {
        showOverlay({
            title: '렌더러 초기화 실패',
            body: overlayParagraph(error.message)
        })
    })
    .finally(() => {
        window.egoverseStartupIntro?.revealMain()
    })

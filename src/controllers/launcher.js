import { el, fragment } from '../components/dom.js'
import { updateLaunchProgress } from '../components/launch-progress.js'

function overlayParagraph(text){
    return el('p', { text: text ?? '' })
}

function overlayListItem(title, message){
    return el('li', {},
        el('strong', { text: title }),
        el('br'),
        document.createTextNode(String(message ?? ''))
    )
}

function overlayList(...items){
    return el('ul', { className: 'overlay-list' }, items.filter(Boolean))
}

function buildLaunchOverlayBody(result){
    const errorDetailItem = typeof result.errorDetail === 'string' && result.errorDetail.trim().length > 0
        ? overlayListItem('오류 상세', result.errorDetail)
        : null

    if(result.preflight == null){
        return fragment(
            overlayParagraph(result.message),
            overlayList(errorDetailItem)
        )
    }

    if(result.mode === 'blocked'){
        const items = result.preflight.diagnostics
            .filter(diagnostic => diagnostic.blocking || diagnostic.level === 'warning' || diagnostic.level === 'error')
            .map(diagnostic => overlayListItem(diagnostic.title, diagnostic.message))

        return fragment(
            overlayParagraph(result.message),
            overlayList(...items, errorDetailItem)
        )
    }

    if(result.mode === 'failed'){
        return fragment(
            overlayParagraph(result.message),
            overlayList(errorDetailItem)
        )
    }

    if(result.mode === 'terminating'){
        return fragment(
            overlayParagraph(result.message),
            result.processId != null ? overlayList(overlayListItem('프로세스 ID', result.processId)) : null
        )
    }

    return overlayParagraph(result.message)
}

export function createLauncherController({
    state,
    render,
    handleSignIn,
    dismissOverlay,
    showOverlay,
    hideOverlay
}){
    let lastEndedProcessId = null

    async function handleLaunchEnded(launchState){
        lastEndedProcessId = launchState?.processId ?? null
        state.launchProgress = null
        state.minecraftProcessId = null
        render()
        await hideOverlay()
        const exitCode = launchState?.exitCode
        const abnormalExit = launchState?.terminationRequested !== true
            && Number.isInteger(exitCode)
            && exitCode !== 0

        showOverlay({
            title: abnormalExit ? '비정상 종료' : '실행 종료',
            body: abnormalExit
                ? fragment(
                    overlayParagraph(`마인크래프트가 종료 코드 ${exitCode}(으)로 종료되었습니다.`),
                    overlayList(
                        typeof launchState?.errorDetail === 'string' && launchState.errorDetail.length > 0
                            ? overlayListItem('충돌 원인', launchState.errorDetail)
                            : null,
                        typeof launchState?.crashReportPath === 'string' && launchState.crashReportPath.length > 0
                            ? overlayListItem('충돌 보고서', launchState.crashReportPath)
                            : null,
                        typeof launchState?.logPath === 'string' && launchState.logPath.length > 0
                            ? overlayListItem('프로세스 로그', launchState.logPath)
                            : null
                    )
                )
                : overlayParagraph('마인크래프트가 종료되었습니다.')
        })
    }

    async function handleLaunch(){
        if(state.pendingAction != null){
            return
        }

        state.pendingAction = 'launch'
        state.launchProgress = { label: '실행 설정을 불러오는 중', progress: 0.06 }
        lastEndedProcessId = null
        render()

        try {
            const result = await window.egoverseLauncher.launch()

            if(result.mode === 'ignored' && typeof result.message !== 'string'){
                return
            }

            if(['launched', 'already-running'].includes(result.mode) && result.processId != null){
                if(result.processId !== lastEndedProcessId){
                    state.minecraftProcessId = result.processId
                }
                return
            }

            showOverlay({
                title: '실행 확인',
                body: buildLaunchOverlayBody(result)
            })
        } finally {
            state.pendingAction = null
            state.launchProgress = null
            render()
        }
    }

    function promptTerminateMinecraft(){
        showOverlay({
            title: '게임 종료',
            body: overlayParagraph('게임을 종료하시겠습니까?'),
            actions: fragment(
                el('button', {
                    className: 'secondary-button overlay-confirm-button terminate-confirmation-button',
                    text: '예',
                    dataset: { confirmTerminateMinecraft: 'true' },
                    attrs: { type: 'button' }
                }),
                el('button', {
                    className: 'secondary-button overlay-confirm-button terminate-confirmation-button',
                    text: '아니오',
                    dataset: { cancelTerminateMinecraft: 'true' },
                    attrs: { type: 'button' }
                })
            )
        })
    }

    async function handleTerminateMinecraft(){
        if(state.pendingAction != null){
            return
        }

        state.pendingAction = 'terminate'
        render()

        try {
            showOverlay({ title: '게임 종료', body: overlayParagraph('종료 명령을 보내는 중입니다.') })

            const result = await window.egoverseLauncher.terminateMinecraft()

            if(result.mode === 'not-running'){
                state.minecraftProcessId = null
            }

            showOverlay({
                title: result.ok ? '종료 요청' : '경고',
                body: buildLaunchOverlayBody(result)
            })
        } catch (error) {
            showOverlay({
                title: '종료 실패',
                body: overlayParagraph(error.message)
            })
        } finally {
            state.pendingAction = null
            render()
        }
    }

    async function handleLaunchButtonClick(){
        if(state.pendingAction != null || state.bootstrap?.serverManifest == null){
            return
        }

        if(state.minecraftProcessId != null){
            promptTerminateMinecraft()
            return
        }

        if(state.bootstrap.authSummary.signedIn || await handleSignIn({ launchAfterSignIn: true })){
            await handleLaunch()
        }
    }

    async function handleLaunchStateChanged(launchState){
        if(launchState?.stage === 'game-ended'){
            await handleLaunchEnded(launchState)
            return
        }

        if(state.pendingAction !== 'launch' || lastEndedProcessId != null){
            return
        }

        state.launchProgress = launchState
        updateLaunchProgress(document.getElementById('launch-progress'), launchState)
    }

    return {
        handleLaunch,
        handleLaunchButtonClick,
        handleLaunchEnded,
        handleLaunchStateChanged,
        handleTerminateMinecraft,
        promptTerminateMinecraft,
        cancelTerminateMinecraft: dismissOverlay
    }
}

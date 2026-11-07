import { el, iconImage } from '../components/dom.js'
import { buildAccountAvatar } from '../components/account-avatar.js'

function viewHeader(title, eyebrow){
    return el('header', { className: 'terminal-view__header' },
        el('div', { className: 'terminal-view__heading' },
            eyebrow != null ? el('p', { className: 'terminal-kicker', text: eyebrow }) : null,
            el('h2', { className: 'terminal-view__title', text: title })
        ),
        el('button', {
            className: 'terminal-icon-button terminal-view__back back-to-landing-button',
            attrs: {
                type: 'button',
                'aria-label': '홈으로 돌아가기',
                title: '홈으로 돌아가기'
            }
        },
            iconImage('./assets/game.svg')
        )
    )
}

export function renderLoginView(state){
    const { authSummary: auth } = state.bootstrap

    if(auth.signedIn){
        return el('section', { className: 'terminal-view' },
            viewHeader('계정', '프로필'),
            el('article', { className: 'terminal-panel terminal-panel--center' },
                el('div', { className: 'account-summary' },
                    el('div', { className: 'account-avatar-shell' },
                        el('div', { className: 'account-avatar-card account-avatar-card--head' },
                            buildAccountAvatar(auth, {
                                className: 'account-avatar account-avatar--head',
                                alt: `${auth.playerName} 헤드 스킨`
                            })
                        )
                    ),
                    el('div', { className: 'account-profile-copy' },
                        el('h4', { className: 'account-name', text: auth.playerName }),
                        el('button', {
                            className: 'secondary-button icon-only-button account-sign-out-button',
                            attrs: {
                                id: 'sign-out-button',
                                type: 'button',
                                disabled: state.pendingAction != null ? '' : null,
                                'aria-busy': state.pendingAction != null,
                                'aria-label': '연결 해제',
                                title: '연결 해제'
                            }
                        }, iconImage('./assets/logout.svg'))
                    )
                )
            )
        )
    }

    return el('section', { className: 'terminal-view' },
        viewHeader('연결 필요', '계정'),
        el('article', { className: 'terminal-panel terminal-panel--center' },
            el('p', { className: 'plain-copy compact', text: '마이크로소프트 계정으로 로그인하세요.' }),
            el('div', { className: 'actions account-connect-actions' },
                el('button', {
                    className: 'primary-button icon-only-button',
                    attrs: {
                        id: 'sign-in-button',
                        type: 'button',
                    disabled: state.pendingAction != null ? '' : null,
                    'aria-busy': state.pendingAction != null,
                        'aria-label': '계정 연결',
                        title: '계정 연결'
                    }
                }, iconImage('./assets/login.svg'))
            )
        )
    )
}

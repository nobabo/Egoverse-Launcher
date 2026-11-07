import { el } from './dom.js'

export const DEFAULT_ACCOUNT_AVATAR = './assets/account-avatar.svg'

export function buildAccountAvatarSources(account){
    const profileId = typeof account?.profileId === 'string' ? account.profileId.trim() : ''
    const playerName = typeof account?.playerName === 'string' ? account.playerName.trim() : ''
    const validUuid = /^(?:[a-f\d]{32}|[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12})$/i.test(profileId)
    const identifier = validUuid
        ? profileId.replaceAll('-', '').toLowerCase()
        : /^[a-z\d_]{1,16}$/i.test(playerName) ? playerName : null

    if(identifier == null){
        return []
    }

    return [
        `https://mc-heads.net/avatar/${identifier}/160.png`,
        `https://minotar.net/helm/${identifier}/160.png`
    ]
}

export function buildAccountAvatar(account, { className = 'account-stack-avatar-image', alt = '' } = {}){
    const sources = buildAccountAvatarSources(account)
    const image = el('img', {
        className,
        attrs: {
            src: DEFAULT_ACCOUNT_AVATAR,
            alt,
            'aria-hidden': alt ? null : 'true',
            decoding: 'async',
            referrerpolicy: 'no-referrer'
        },
        dataset: { accountAvatar: sources[0] ?? DEFAULT_ACCOUNT_AVATAR },
        props: { draggable: false }
    })

    // Keep the bundled avatar visible until a remote image has actually decoded.
    // A failed or stalled service must never put a broken image in the account button.
    if(sources.length > 0){
        const loader = new window.Image()
        let nextSource = 0
        const loadNext = () => {
            if(nextSource < sources.length){
                loader.src = sources[nextSource++]
            }
        }
        loader.referrerPolicy = 'no-referrer'
        loader.onload = () => {
            if(loader.naturalWidth > 0){
                image.src = loader.src
            } else {
                loadNext()
            }
        }
        loader.onerror = loadNext
        loadNext()
    }

    image.onerror = () => {
        if(image.getAttribute('src') !== DEFAULT_ACCOUNT_AVATAR){
            image.src = DEFAULT_ACCOUNT_AVATAR
        }
    }
    return image
}

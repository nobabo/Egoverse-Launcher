import { el } from './dom.js'

export function updateLaunchProgress(panel, status){
    if(panel == null){
        return
    }
    panel.hidden = status == null
    if(panel.hidden){
        return
    }

    const label = panel.querySelector('.launch-progress__label')
    const message = status.label || '게임 준비 중'
    if(label.textContent !== message){
        label.textContent = message
    }
    const meter = panel.querySelector('progress')
    meter.hidden = !Number.isFinite(status.progress)
    if(!meter.hidden){
        meter.value = Math.round(Math.min(1, Math.max(0, status.progress)) * 100)
    }
}

export function buildLaunchProgress(status){
    const panel = el('div', { className: 'launch-progress', attrs: { id: 'launch-progress' } },
        el('span', { className: 'launch-progress__label', attrs: { role: 'status' } }),
        el('progress', { attrs: { max: 100, 'aria-label': '게임 준비 진행률' } })
    )
    updateLaunchProgress(panel, status)
    return panel
}

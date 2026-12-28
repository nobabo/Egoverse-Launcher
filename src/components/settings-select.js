const boundHosts = new WeakSet()

function setOpen(root, open) {
    root.querySelector('.custom-select__menu').hidden = !open
    root.querySelector('.custom-select__trigger').setAttribute('aria-expanded', String(open))
}

export function bindSettingsSelectEvents(host = document) {
    if (boundHosts.has(host)) {
        return
    }
    boundHosts.add(host)

    host.addEventListener('click', (event) => {
        const root = event.target.closest?.('.custom-select')
        host.querySelectorAll('.custom-select').forEach((other) => {
            if (other !== root) {
                setOpen(other, false)
            }
        })
        if (root == null) {
            return
        }

        const trigger = root.querySelector('.custom-select__trigger')
        const option = event.target.closest('.custom-select__option')
        if (option != null) {
            const select = root.querySelector('select')
            select.value = option.dataset.value
            root.querySelector('.custom-select__value').textContent = option.textContent
            root.querySelectorAll('.custom-select__option').forEach((item) => {
                item.setAttribute('aria-selected', String(item === option))
            })
            select.dispatchEvent(new Event('change', { bubbles: true }))
            setOpen(root, false)
            trigger.focus()
        } else if (trigger.contains(event.target)) {
            const open = root.querySelector('.custom-select__menu').hidden
            setOpen(root, open)
            if (open) {
                root.querySelector('[aria-selected="true"]')?.focus()
            }
        }
    })

    host.addEventListener('keydown', (event) => {
        const root = event.target.closest?.('.custom-select')
        if (root == null) {
            return
        }
        if (event.key === 'Escape') {
            if (root.querySelector('.custom-select__menu').hidden) {
                return
            }
            event.preventDefault()
            setOpen(root, false)
            root.querySelector('.custom-select__trigger').focus()
            return
        }
        if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) {
            return
        }
        event.preventDefault()
        setOpen(root, true)
        const options = [...root.querySelectorAll('.custom-select__option')]
        const current = options.indexOf(event.target)
        const index =
            event.key === 'Home'
                ? 0
                : event.key === 'End'
                  ? options.length - 1
                  : (current + (event.key === 'ArrowDown' ? 1 : -1) + options.length) % options.length
        options[index]?.focus()
    })
    host.addEventListener('focusout', (event) => {
        const root = event.target.closest?.('.custom-select')
        if (root != null && !root.contains(event.relatedTarget)) {
            setOpen(root, false)
        }
    })
}

// What an agent reads on a page, and how it points at something. It gets the functions of `page.js`, and gives back plain data.
((page) => {
  const { roles, canBeUsed, everywhere, isShown, hasHand, textOf, labelOf, textAround, targetAt, choicesOf, spotIn, topAt, tagOf } = page.parts
  // They get a line of their own, with their state. A link or a cell is a part of the text around it.
  const told = ['button', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'option', 'tab', 'checkbox', 'radio', 'switch', 'combobox', 'slider',
    'spinbutton', 'searchbox', 'textbox']
  const hasState = `button, input, select, textarea, summary, ${told.map((role) => `[role=${role}]`).join(', ')}`
  const notRead = ['script', 'style', 'noscript', 'template', 'title', 'desc', 'defs']
  const canBeOn = ['checkbox', 'radio', 'switch', 'menuitemcheckbox', 'menuitemradio']
  const isId = /^@[0-9a-z]{1,7}$/
  const longestLine = 200

  const oneLine = (text) => text.replace(/\s+/g, ' ').trim()
  const cut = (text, longest) => (text.length > longest ? `${text.slice(0, longest)}…` : text)
  const isIn = (element, part) => {
    for (let one = element; one; one = one.parentNode ?? one.host) if (one === part) return true
    return false
  }
  const isWritable = (element) => element.isContentEditable && !element.parentElement?.isContentEditable
  // Libraries keep a second field for forms, which nobody sees.
  const isForNobody = (element) => element.localName === 'input' && element.getAttribute('aria-hidden') === 'true'

  const roleOf = (element) => {
    const role = element.getAttribute('role')?.trim().split(/\s+/)[0]
    if (role) return role
    const { localName, type } = element
    if (localName === 'a') return 'link'
    if (localName === 'textarea' || isWritable(element)) return 'textbox'
    if (localName === 'select') return element.multiple ? 'listbox' : 'combobox'
    if (localName !== 'input') return localName
    if (['button', 'submit', 'reset', 'image'].includes(type)) return 'button'
    const others = { range: 'slider', number: 'spinbutton', search: 'searchbox', text: 'textbox', email: 'textbox', tel: 'textbox', url: 'textbox' }
    return others[type] ?? type
  }

  // What a label is for. Libraries that draw a list themselves only point back at the label. Null when nobody can use it.
  const fieldOf = (label) => {
    const pointing = label.id ? label.getRootNode().querySelectorAll(`[aria-labelledby~=${JSON.stringify(label.id)}]`) : []
    const fields = [label.control, ...[...pointing].filter((element) => element.matches(hasState))]
    return fields.find((field) => field && isShown(field) && !isForNobody(field)) ?? null
  }

  const isDisabled = (element) => {
    const isOff = (one) => Boolean(one?.closest(':disabled, [aria-disabled=true]'))
    return isOff(element) || isOff(element.control)
  }
  const focused = () => {
    let element = document.activeElement
    while (element?.shadowRoot?.activeElement) element = element.shadowRoot.activeElement
    return element
  }

  // A label can lie around its field. What is chosen in the field is no part of the name.
  const labelAround = (element) => {
    const words = (node) => {
      if (node.nodeType === Node.TEXT_NODE) return node.data
      if (node.matches?.('button, input, select, textarea')) return ''
      return [...node.childNodes].map(words).join(' ')
    }
    return [...(element.labels ?? [])].filter((label) => label.contains(element)).map(words).join(' ')
  }
  const namesOf = (element) => {
    const attribute = (name) => element.getAttribute(name)
    const isPressed = ['button', 'submit', 'reset'].includes(element.type)
    const all = [
      labelOf(element), labelAround(element), attribute('aria-label'), textOf(element), attribute('placeholder'), attribute('title'),
      isPressed ? element.value : '', attribute('name'), attribute('alt'),
    ]
    return all.filter(Boolean).map(oneLine).filter(Boolean)
  }
  // The text of a list, a slider or a text field is what was chosen or typed.
  const hasOwnValue = (element) => ['combobox', 'listbox', 'slider', 'spinbutton', 'textbox', 'searchbox'].includes(roleOf(element))
  const nameOf = (element) => {
    const value = hasOwnValue(element) ? oneLine(textOf(element)) : null
    return cut(namesOf(element).find((name) => name !== value) ?? '', longestLine)
  }

  // An agent may know that a secret is filled in, but never which one.
  const isSecret = (element) => element.type === 'password' || /password|one-time-code|\bcc-/.test(element.autocomplete ?? '')
  const valueOf = (element) => {
    const role = roleOf(element)
    if (canBeOn.includes(role)) {
      const isOn = element.localName === 'input' ? String(element.checked) : element.getAttribute('aria-checked')
      return { true: 'on', mixed: 'partly on' }[element.indeterminate ? 'mixed' : isOn] ?? 'off'
    }
    const quoted = (value) => JSON.stringify(cut(value, longestLine))
    if (element.localName === 'select') return quoted([...element.selectedOptions].map((option) => option.label).join(', '))
    if (['input', 'textarea'].includes(element.localName) && role !== 'button') {
      return isSecret(element) && element.value ? '(filled in)' : quoted(element.value)
    }
    if (!hasOwnValue(element)) return null
    return quoted(element.getAttribute('aria-valuetext') ?? element.getAttribute('aria-valuenow') ?? oneLine(textOf(element)))
  }
  const describe = (element) => {
    const says = (name) => element.getAttribute(name) === 'true'
    const states = [
      [isDisabled(element), 'disabled'], [focused() === element, 'focused'], [says('aria-selected'), 'selected'], [says('aria-pressed'), 'pressed'],
      [says('aria-expanded'), 'open'], [says('aria-invalid'), 'invalid'],
    ].filter(([is]) => is).map(([, state]) => state)
    const value = valueOf(element)
    const state = states.length ? ` (${states.join(', ')})` : ''
    return `[${roleOf(element)}] ${nameOf(element)}`.trimEnd() + (value === null ? '' : ` = ${value}`) + state
  }

  const textIn = (parts) => {
    const lines = ['']
    const add = (text) => { lines[lines.length - 1] += text }
    const goOn = () => { if (lines.at(-1).trim()) lines.push('') }
    const childrenOf = (node) => {
      if (node.shadowRoot) return node.shadowRoot.childNodes
      const given = node.localName === 'slot' ? node.assignedNodes() : []
      return given.length ? given : node.childNodes
    }
    const walk = (node, style) => {
      if (node.nodeType === Node.TEXT_NODE) {
        if (style?.visibility !== 'visible' || style.opacity === '0') return
        if (!style.whiteSpace.startsWith('pre')) return add(node.data.replace(/\s+/g, ' '))
        node.data.split('\n').forEach((line, place) => {
          if (place) goOn()
          add(line)
        })
        return
      }
      if (!(node instanceof Element) || notRead.includes(node.localName) || isForNobody(node)) return
      const own = getComputedStyle(node)
      if (own.display !== 'contents' && !node.checkVisibility()) return
      if (node.localName === 'br') return goOn()
      const hasOwnLine = (node.matches(hasState) || isWritable(node)) && !node.querySelector(hasState)
      if (hasOwnLine) {
        if (own.visibility !== 'visible') return
        goOn()
        add(describe(node))
        return goOn()
      }
      // The line of a field has its label already.
      const field = node.localName === 'label' ? fieldOf(node) : null
      if (field) return isIn(field, node) ? walk(field, own) : undefined
      const isBlock = !/^(inline|contents|table-cell|ruby)/.test(own.display)
      if (isBlock) goOn()
      if (own.display === 'table-cell') add('\t')
      if (own.display.startsWith('inline-')) add(' ')
      childrenOf(node).forEach((child) => walk(child, own))
      if (own.display.startsWith('inline-')) add(' ')
      if (isBlock) goOn()
    }
    for (const part of parts) {
      goOn()
      walk(part, null)
    }
    return lines.map((line) => line.trim().replace(/ {2,}/g, ' ')).filter(Boolean).join('\n')
  }

  const isOnScreen = (element) => {
    const { left, top, right, bottom, width, height } = element.getBoundingClientRect()
    return !width || !height || (right > 0 && bottom > 0 && left < innerWidth && top < innerHeight)
  }
  const isOuter = (element, _, all) => !all.some((other) => other !== element && isIn(element, other))
  // The page behind it can't be used, and most libraries tell that in one of these ways.
  const isAlone = (dialog) => {
    const isHidden = (part) => part.getAttribute('aria-hidden') === 'true' && !isIn(dialog, part) && textOf(part)
    return dialog.matches(':modal, [aria-modal=true], [role=alertdialog]') || [...document.body.children].some(isHidden)
  }
  // What lies over the page, the last one first. Null when the page itself can be used.
  const inFront = () => {
    const open = everywhere('dialog[open], [role=dialog], [role=alertdialog]').filter(isShown).filter(isOnScreen).filter(isOuter)
    if (!open.some(isAlone)) return null
    // Such as a list that opened in a dialog, which libraries put next to it.
    const lists = everywhere('[role=menu], [role=listbox], [popover]').filter((list) => {
      const isBehind = list.closest('[aria-hidden=true]') || !isShown(list) || open.some((dialog) => isIn(list, dialog))
      return !isBehind && (list.matches(':popover-open') || !document.querySelector(':modal'))
    })
    return [...lists.filter(isOuter), ...open.reverse()]
  }
  // Null when there is no such part.
  const partsOf = (within) => {
    if (!within) return inFront() ?? [document.body]
    try {
      const found = everywhere(within).filter(isShown).filter(isOuter)
      return found.length ? found : null
    } catch {
      return null
    }
  }

  const usable = () => everywhere(canBeUsed).filter((element) => isShown(element) && !isForNobody(element))
  const plain = () => everywhere('body *').filter((element) => isShown(element) && !element.matches(canBeUsed))
  const numberOf = (text) => {
    let number = 0x811c9dc5
    for (let place = 0; place < text.length; place++) number = Math.imul(number ^ text.charCodeAt(place), 0x01000193) >>> 0
    return `@${number.toString(36)}`
  }
  const inGroups = (all, keyOf) => {
    const groups = new Map()
    for (const element of all) {
      const key = keyOf(element)
      groups.set(key, [...(groups.get(key) ?? []), element])
    }
    return groups
  }
  // Made of what people see, so the same button has the same id in both versions, and another button never gets it.
  // `around` is only there for those with the same name.
  const idsOf = (all) => {
    const ids = new Map()
    for (const [key, same] of inGroups(all, (element) => `${roleOf(element)}\n${nameOf(element)}`)) {
      if (same.length === 1) {
        ids.set(same[0], { id: numberOf(key), around: null })
        continue
      }
      for (const [around, group] of inGroups(same, (element) => textAround(element, same))) {
        group.forEach((element, place) => {
          const which = group.length > 1 ? `\n${place} of ${group.length}` : ''
          ids.set(element, { id: numberOf(`${key}\n${around}${which}`), around: oneLine(around) })
        })
      }
    }
    return ids
  }
  const line = (element, { id, around }) => {
    const place = around && around !== nameOf(element) ? `, in ${JSON.stringify(cut(around, 80))}` : ''
    return `${id} ${describe(element)}${place}`
  }

  const isInner = (element, _, all) => !all.some((other) => other !== element && element.contains(other))
  // A label and its field have the same name.
  const isNoLabel = (element, _, all) => !(element.localName === 'label' && all.includes(fieldOf(element)))
  const lookFor = (name) => {
    if (isId.test(name.trim())) {
      for (const all of [usable, plain]) {
        const found = [...idsOf(all())].filter(([, { id }]) => id === name.trim())
        if (found.length) return found.map(([element]) => element)
      }
    }
    const written = name.trim().match(/^(\w+)\s+"(.+)"$/) ?? name.trim().match(/^\[(\w+)\]\s*(.+)$/)
    const role = written && [...roles, 'label', 'summary', 'password', 'date', 'file', 'listbox'].includes(written[1]) ? written[1] : null
    const wanted = oneLine(role ? written[2] : name).toLowerCase()
    const named = (isRight) => () => usable()
      .filter((element) => (!role || roleOf(element) === role) && namesOf(element).some((one) => isRight(one.toLowerCase())))
      .filter(isInner).filter(isNoLabel)
    const byText = () => everywhere('body *').filter(isShown).filter((element) => oneLine(textOf(element)).toLowerCase() === wanted).filter(isInner)
    const bySelector = () => {
      try {
        return everywhere(name).filter(isShown)
      } catch {
        return []
      }
    }
    const [exact, partly] = [named((one) => one === wanted), named((one) => one.includes(wanted))]
    for (const look of role ? [exact, partly, bySelector] : [exact, byText, partly, bySelector]) {
      const found = look()
      if (found.length) return found
    }
    return []
  }

  return {
    // More than one is no answer, because the wrong button can delete something.
    findNamed(name) {
      const found = lookFor(name)
      const nothing = { pointed: null, spot: null, place: null, isDisabled: false, cover: null }
      if (found.length !== 1) {
        const [ids, others] = found.length ? [idsOf(usable()), found.every((one) => one.matches(canBeUsed)) ? null : idsOf(plain())] : []
        const matches = found.slice(0, 10).map((element) => line(element, ids.get(element) ?? others.get(element)))
        return { count: found.length, matches, ...nothing }
      }
      const [element] = found
      element.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
      // Of a field that a page draws itself, people click on the label.
      const places = [element, ...[...(element.labels ?? [])].filter(isShown)]
      const free = places.map((one) => ({ one, spot: spotIn(one, { x: 0.5, y: 0.5 }) })).find(({ spot }) => spot)
      const used = free?.one ?? element
      const { left, top, width, height } = used.getBoundingClientRect()
      const middle = { x: left + width / 2, y: top + height / 2 }
      const above = free ? null : topAt(middle.x, middle.y)
      const own = element.getBoundingClientRect()
      return {
        count: 1,
        matches: [],
        pointed: { target: targetAt(used, middle.x, middle.y), choices: choicesOf(element) },
        spot: free?.spot ?? null,
        place: { x: own.left + scrollX, y: own.top + scrollY, width: own.width, height: own.height },
        isDisabled: isDisabled(element),
        cover: above && !element.contains(above) ? tagOf(above) : null,
      }
    },
    read(within) {
      const parts = document.body && partsOf(within)
      return { text: parts ? textIn(parts) : '', isMissing: !parts, hidesPage: Boolean(!within && document.body && inFront()) }
    },
    // All that can be clicked, with an id to do it with.
    list(within) {
      const parts = document.body && partsOf(within)
      if (!parts) return { text: '', isMissing: true, hidesPage: false }
      const isWanted = (element) => parts.some((part) => isIn(element, part))
      const known = usable()
      // A layer that only catches the focus has no name.
      const controls = known.filter((element) => isWanted(element) && !(element.localName === 'label' && fieldOf(element)) &&
        (element.matches(`${hasState}, a`) || nameOf(element)))
      const others = plain()
      const isFirstHand = (element) => hasHand(element) && !(element.parentElement && hasHand(element.parentElement))
      const clicked = others.filter((element) => isWanted(element) && isFirstHand(element) && nameOf(element) && !element.closest(canBeUsed) &&
        !controls.some((control) => element.contains(control)))
      const ids = idsOf(known)
      const otherIds = clicked.length ? idsOf(others) : null
      const lines = [...controls.map((element) => line(element, ids.get(element))), ...clicked.map((element) => line(element, otherIds.get(element)))]
      return { text: lines.join('\n'), isMissing: false, hidesPage: Boolean(!within && inFront()) }
    },
    hasText: (text) => Boolean(document.body) && oneLine(textIn([document.body])).toLowerCase().includes(oneLine(text).toLowerCase()),
    // It stays the same when nothing happens on the page. Null while the page loads.
    mark() {
      if (document.readyState !== 'complete' || !document.body) return null
      return [location.href, document.getElementsByTagName('*').length, document.body.textContent.length].join(' ')
    },
  }
})

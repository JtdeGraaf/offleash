// Runs inside the page, to find out what the user pointed at. It gives back plain data, or null.
(() => {
  // Other roles, such as `main` or `list`, are of large parts with many things in them.
  const roles = ['button', 'link', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'option', 'tab', 'checkbox', 'radio', 'switch',
    'combobox', 'slider', 'spinbutton', 'searchbox', 'textbox', 'treeitem', 'gridcell']
  const controls = ['a, button, input, select, textarea, label, summary', ...roles.map((role) => `[role=${role}]`)].join(', ')
  // One below zero is only there for scripts.
  const canBeUsed = `${controls}, [tabindex]:not([tabindex^="-"])`
  // Libraries make these up, so another version has other ones.
  const madeUpId = /^(:r|«r|_r_|radix-|headlessui-)/

  // What is on top there.
  const topAt = (x, y) => {
    let found = document.elementFromPoint(x, y)
    while (found?.shadowRoot) {
      const inside = found.shadowRoot.elementFromPoint(x, y)
      if (!inside || inside === found) break
      found = inside
    }
    return found
  }
  const hasHand = (element) => getComputedStyle(element).cursor === 'pointer'
  // What a click there is for.
  const usedAt = (found) => {
    const usable = found?.closest(canBeUsed)
    if (!usable) return found
    // A part that can have the focus can have other things to click in it, such as rows.
    return !usable.matches(controls) && hasHand(found) && !hasHand(usable) ? found : usable
  }
  const at = (x, y) => usedAt(topAt(x, y))

  // Components can keep their elements in a part of their own.
  let roots
  const everywhere = (selector) => {
    const withParts = (root) => {
      const hosts = [...root.querySelectorAll('*')].filter((element) => element.shadowRoot)
      return [root, ...hosts.flatMap((host) => withParts(host.shadowRoot))]
    }
    roots ??= withParts(document)
    return roots.flatMap((root) => [...root.querySelectorAll(selector)])
  }

  // Such as a layer behind an open menu, which only catches clicks.
  const isEmptyLayer = (element) => {
    const { backgroundColor, backgroundImage, borderStyle } = getComputedStyle(element)
    const isSeen = backgroundColor !== 'rgba(0, 0, 0, 0)' || backgroundImage !== 'none' || borderStyle !== 'none'
    return element.localName === 'div' && !element.shadowRoot && !element.childNodes.length && !isSeen
  }
  // What the user sees there, to choose it instead of using it.
  const seenAt = (x, y) => {
    const [top, ...below] = document.elementsFromPoint(x, y)
    const found = top && isEmptyLayer(top) ? below.find((element) => !isEmptyLayer(element)) : topAt(x, y)
    return usedAt(found)
  }

  const isShown = (element) => element.checkVisibility({ visibilityProperty: true }) && element.getClientRects().length > 0
  const textOf = (element) => (element.innerText ?? '').trim().slice(0, 200)

  // The wrong field only gets some text. The wrong button can delete something.
  const isField = (element) => {
    const isPressed = ['button', 'submit', 'reset', 'image', 'checkbox', 'radio'].includes(element.type)
    return ['input', 'select', 'textarea'].includes(element.localName) && !isPressed
  }

  // A click there does nothing by itself, such as beside an open menu to close it.
  const isPlain = (element) => !element.closest(canBeUsed) && !hasHand(element)

  const idOf = (element) => (madeUpId.test(element.id) ? '' : element.id)
  // The names of some libraries change with every small change of a style.
  const classOf = (element) => [...element.classList].filter((name) => !/^(css|sc|jss)-|\d{3,}/.test(name)).join(' ')
  const ownText = (element) => (element.childElementCount ? '' : element.textContent.trim().slice(0, 200))
  // The text that belongs to a field, which stays when the field gets another value or place.
  const labelOf = (element) => {
    const ids = (element.getAttribute('aria-labelledby') ?? '').split(/\s+/)
    const labels = [...ids.map((id) => id && element.getRootNode().getElementById?.(id)), ...(element.labels ?? [])]
    return labels.filter((label) => label && !label.contains(element)).map(textOf).join(' ').trim()
  }

  // How an element can be found again, the surest way first.
  const ways = (element) => {
    const attribute = (name) => [name, element.getAttribute(name)]
    const id = idOf(element)
    if (element === document.body || element === document.documentElement) return [['only', 'one']]
    if (isPlain(element)) {
      const plain = [
        ['id', id], attribute('data-testid'), ['ownText', ownText(element)], ['class', classOf(element)], attribute('alt'), attribute('src'),
      ]
      return plain.filter(([, value]) => value)
    }
    return [
      ['id', id], ['label', labelOf(element)], attribute('data-testid'), attribute('name'), attribute('aria-label'), attribute('href'),
      ['text', textOf(element)], attribute('placeholder'),
      ['type', isField(element) ? element.type : null],
    ].filter(([, value]) => value)
  }
  // The components that it is a part of. Nothing outside of them is ever the same thing.
  const componentsOf = (element) => {
    const { host } = element.getRootNode()
    return host ? `${componentsOf(host)} ${host.localName}` : ''
  }
  const findAll = (tag, components, way, value) => everywhere(tag).filter((element) => {
    if (!isShown(element) || componentsOf(element) !== components) return false
    if (way === 'only') return true
    if (way === 'text') return textOf(element) === value
    if (way === 'ownText') return ownText(element) === value
    if (way === 'class') return classOf(element) === value
    if (way === 'label') return labelOf(element) === value
    return (way === 'type' ? element.type : element.getAttribute(way)) === value
  })

  // The text of the largest part with only this one of `all` in it, such as its row in a list.
  const textAround = (element, all) => {
    const hasOther = (part) => all.some((other) => other !== element && part.contains(other))
    let part = element
    while (part.parentElement && !hasOther(part.parentElement)) part = part.parentElement
    return textOf(part)
  }

  // The label of the field that an element is a part of, such as the arrow of a list. It stays when the layout changes.
  const fieldAround = (element, all) => {
    for (let part = element.parentElement; part; part = part.parentElement) {
      if (all.some((other) => other !== element && part.contains(other))) return null
      const label = part.querySelector('label, legend')
      const field = part.querySelector('input[name], select[name], textarea[name]')
      const name = (label && textOf(label)) || field?.name
      if (name) return name
    }
    return null
  }

  const orderOf = (element) => {
    const all = findAll(element.localName, componentsOf(element), 'only', 'one')
    return { place: all.indexOf(element), count: all.length }
  }
  // Only to look at it, because it can be another one.
  const findByOrder = ({ tag, components, order }) => {
    const all = findAll(tag, components, 'only', 'one')
    return order && all.length === order.count ? all[order.place] ?? null : null
  }

  const describe = (element) => ({
    tag: element.localName,
    components: componentsOf(element),
    isPlain: isPlain(element),
    order: orderOf(element),
    ways: ways(element).map(([way, value]) => {
      const all = findAll(element.localName, componentsOf(element), way, value)
      const around = all.length > 1 ? textAround(element, all) : null
      const isOnlyOne = (field) => all.filter((other) => fieldAround(other, all) === field).length === 1
      const field = all.length > 1 ? [fieldAround(element, all)].filter(isOnlyOne)[0] ?? null : null
      return { way, value, around, field, place: all.indexOf(element), count: all.length }
    }),
  })

  const find = (target) => {
    for (const { way, value, around, field, place, count } of target.ways) {
      const all = findAll(target.tag, target.components, way, value)
      if (all.length === 1 && count === 1) return all[0]
      const ofField = field ? all.filter((element) => fieldAround(element, all) === field) : []
      if (ofField.length === 1) return ofField[0]
      const same = around ? all.filter((element) => textAround(element, all) === around) : []
      if (same.length === 1) return same[0]
      if (all.length === count && place >= 0 && (target.isPlain || isField(all[place]))) return all[place]
    }
    // They often have no name at all, and a click on a plain one does nothing by itself.
    const isDrawn = ['canvas', 'img', 'svg', 'video'].includes(target.tag)
    return isDrawn && target.isPlain ? findByOrder(target) : null
  }

  // Whether the mouse gets to the element there, and to nothing else that does something.
  const isFree = (element, x, y) => {
    const top = topAt(x, y)
    if (!top) return false
    const usable = top.closest(canBeUsed)
    if (usedAt(top) === element) return true
    const isOther = hasHand(top) && !hasHand(element)
    return element.contains(top) && !isOther && (!usable || usable.contains(element))
  }

  // Where the pointer goes on an element that was found: the same place inside of it, or else where nothing covers it.
  const spotIn = (element, inside, isRight = isFree) => {
    const { left, top, width, height } = element.getBoundingClientRect()
    const spot = ([across, down]) => {
      const within = (start, length, part) => start + Math.min(Math.max(length * part, Math.min(1, length / 2)), length - Math.min(1, length / 2))
      return { x: within(left, width, across), y: within(top, height, down) }
    }
    const steps = [0.5, 0.1, 0.9]
    const others = steps.flatMap((down) => steps.map((across) => [across, down]))
    return [[inside.x, inside.y], ...others].map(spot).find(({ x, y }) => isRight(element, x, y)) ?? null
  }

  const isOnTop = (element, x, y) => element.contains(topAt(x, y))
  const canScroll = (element) => {
    const { overflowX, overflowY } = getComputedStyle(element)
    const [isWider, isHigher] = [element.scrollWidth > element.clientWidth, element.scrollHeight > element.clientHeight]
    return (isWider && /auto|scroll/.test(overflowX)) || (isHigher && /auto|scroll/.test(overflowY))
  }

  const targetAt = (element, x, y) => {
    const { left, top, width, height } = element.getBoundingClientRect()
    return {
      ...describe(element),
      at: { x, y },
      from: { x: left, y: top },
      inside: { x: (x - left) / (width || 1), y: (y - top) / (height || 1) },
    }
  }

  // Waits until the page was drawn, and its own observers know what is on screen. They are told at the same moment.
  const drawn = () => new Promise((done) => {
    const observer = new IntersectionObserver(() => {
      observer.disconnect()
      done()
    })
    observer.observe(document.documentElement)
  })

  const choicesOf = (element) => {
    const isList = element?.localName === 'select' && !element.disabled && !element.multiple && element.size < 2
    if (!isList) return null
    const { left, bottom } = element.getBoundingClientRect()
    const options = [...element.options].map((option) => ({ text: option.label, canBeChosen: !option.disabled }))
    return { spot: { x: left, y: bottom }, options, chosen: element.selectedIndex }
  }

  return {
    pointAt(x, y) {
      const element = at(x, y)
      return element && { target: targetAt(element, x, y), choices: choicesOf(element) }
    },
    // Where the pointer goes to be on the same element. Only a click may bring it on screen.
    spotOf(target, mayScroll) {
      const element = find(target)
      if (!element) return null
      if (mayScroll && !target.isPlain) element.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
      return spotIn(element, target.inside)
    },
    // Null when the element is not here. One that is off screen scrolls with what is around it.
    scrollSpotOf(target) {
      const element = find(target)
      if (!element) return null
      const spot = spotIn(element, target.inside)
      if (spot) return spot
      for (let part = element.parentElement; part && part !== document.body; part = part.parentElement) {
        if (canScroll(part)) return spotIn(part, { x: 0.5, y: 0.5 }, isOnTop)
      }
      return target.at
    },
    // What an agent calls by the text on it. More than one is no answer, because the wrong button can delete something.
    findNamed(name) {
      const wanted = name.trim().toLowerCase()
      const namesOf = (element) => [
        textOf(element), labelOf(element), element.getAttribute('aria-label'), element.getAttribute('placeholder'),
        element.getAttribute('title'), element.getAttribute('name'), ['button', 'submit', 'reset'].includes(element.type) ? element.value : '',
      ].filter(Boolean).map((one) => one.trim().toLowerCase())
      const shown = (selector) => everywhere(selector).filter(isShown)
      const isInner = (element, _, all) => !all.some((other) => other !== element && element.contains(other))
      const bySelector = () => {
        try {
          return shown(name)
        } catch {
          return []
        }
      }
      const tries = [
        () => shown(canBeUsed).filter((element) => namesOf(element).includes(wanted)).filter(isInner),
        () => shown('body *').filter((element) => textOf(element).toLowerCase() === wanted).filter(isInner),
        () => shown(canBeUsed).filter((element) => namesOf(element).some((one) => one.includes(wanted))).filter(isInner),
        bySelector,
      ]
      let found = []
      for (const look of tries) {
        found = look()
        if (found.length) break
      }
      if (found.length !== 1) return { count: found.length, pointed: null, spot: null }
      const [element] = found
      element.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
      const { left, top, width, height } = element.getBoundingClientRect()
      const pointed = { target: targetAt(element, left + width / 2, top + height / 2), choices: choicesOf(element) }
      return { count: 1, pointed, spot: spotIn(element, { x: 0.5, y: 0.5 }) }
    },
    // Null while the page is loading.
    readText() {
      if (document.readyState !== 'complete') return null
      return (document.body?.innerText ?? '').trim()
    },
    middle: () => ({ x: innerWidth / 2, y: innerHeight / 2 }),
    pickAt(x, y) {
      const element = seenAt(x, y)
      if (!element) return null
      const { left, top, width, height } = element.getBoundingClientRect()
      return { target: targetAt(element, x, y), place: { x: left, y: top, width, height } }
    },
    // Where the same element is, from the top left of the page.
    partOf(target) {
      const element = find(target) ?? findByOrder(target)
      if (!element) return null
      const { left, top, width, height } = element.getBoundingClientRect()
      return width && height ? { x: left + scrollX, y: top + scrollY, width, height } : null
    },
    // For people and AI tools to read. What is typed in a field is left out.
    describeAt(x, y) {
      const element = seenAt(x, y)
      if (!element || element === document.body || element === document.documentElement) return ''
      const told = ['id', 'class', 'name', 'type', 'href', 'aria-label', 'placeholder', 'data-testid']
      const attributes = told.filter((name) => element.hasAttribute(name))
        .map((name) => ` ${name}="${element.getAttribute(name).slice(0, 80)}"`)
      return `<${element.localName}${attributes.join('')}>${textOf(element).split('\n')[0].slice(0, 80)}`
    },
    choose(target, text) {
      const list = find(target)
      const place = [...(list?.options ?? [])].findIndex((option) => option.label === text && !option.disabled)
      if (place < 0) return false
      list.focus()
      list.selectedIndex = place
      list.dispatchEvent(new Event('input', { bubbles: true }))
      list.dispatchEvent(new Event('change', { bubbles: true }))
      return true
    },
    // Tells how high the page is.
    async showFrom(top) {
      scrollTo({ top, behavior: 'instant' })
      await drawn()
      return document.documentElement.scrollHeight
    },
    // How much stays out of sight in a large part that scrolls by itself.
    hiddenHeight() {
      const scrolls = (element) => element !== document.documentElement && element.clientHeight >= innerHeight / 2 &&
        /auto|scroll/.test(getComputedStyle(element).overflowY)
      const parts = [...document.querySelectorAll('*')].filter(scrolls)
      return Math.max(0, ...parts.map((part) => part.scrollHeight - part.clientHeight))
    },
    // Animations go to their end. Those without an end go to their start.
    async stopMoving() {
      for (const animation of document.getAnimations()) {
        try {
          animation.finish()
        } catch {
          animation.currentTime = 0
          animation.pause()
        }
      }
      await drawn()
    },
    // An app often goes to another page when nobody is signed in. What it adds behind the path doesn't count.
    howItEnded(asked) {
      const [here, wanted] = [new URL(location.href), new URL(asked)]
      const pathOf = (url) => url.origin + url.pathname.replace(/\/$/, '')
      const isThere = pathOf(here) === pathOf(wanted) && (!wanted.hash || here.hash === wanted.hash)
      const [loaded] = performance.getEntriesByType('navigation')
      const passwords = [...document.querySelectorAll('input[type=password]')]
      return {
        elsewhere: isThere ? null : pathOf(here) + here.hash,
        status: loaded?.responseStatus ?? 0,
        asksPassword: passwords.some((field) => field.getClientRects().length > 0),
      }
    },
    // As the user who is signed in. Null when the app of this page has nothing to read there.
    async readFrom(address) {
      try {
        const answer = await fetch(address, { cache: 'no-store', signal: AbortSignal.timeout(10_000) })
        return answer.ok ? (await answer.text()).slice(0, 200_000) : null
      } catch {
        return null
      }
    },
    // The page of the browser itself has it when nobody answers.
    whyNoAnswer() {
      return document.documentElement.innerText.match(/\bERR_\w+/)?.[0] ?? null
    },
    selectedText() {
      const field = document.activeElement
      if (field?.type === 'password') return ''
      if (typeof field?.selectionStart !== 'number') return String(getSelection())
      return field.value.slice(field.selectionStart, field.selectionEnd)
    },
  }
})()

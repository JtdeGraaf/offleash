// Runs inside the page, to find out what the user pointed at. It gives back plain data, or null.
(() => {
  const canBeUsed = 'a, button, input, select, textarea, label, summary, [role], [tabindex]'
  // Libraries make these up, so another version has other ones.
  const madeUpId = /^(:r|«r|_r_|radix-|headlessui-)/

  const at = (x, y) => {
    let found = document.elementFromPoint(x, y)
    while (found?.shadowRoot) {
      const inside = found.shadowRoot.elementFromPoint(x, y)
      if (!inside || inside === found) break
      found = inside
    }
    return found?.closest(canBeUsed) ?? found
  }

  const isShown = (element) => element.checkVisibility({ visibilityProperty: true }) && element.getClientRects().length > 0
  const textOf = (element) => (element.innerText ?? '').trim().slice(0, 200)

  // The wrong field only gets some text. The wrong button can delete something.
  const isField = (element) => {
    const isPressed = ['button', 'submit', 'reset', 'image', 'checkbox', 'radio'].includes(element.type)
    return ['input', 'select', 'textarea'].includes(element.localName) && !isPressed
  }

  // How an element can be found again, the surest way first.
  const ways = (element) => {
    const attribute = (name) => [name, element.getAttribute(name)]
    const id = madeUpId.test(element.id) ? null : element.id
    return [
      ['id', id], attribute('data-testid'), attribute('name'), attribute('aria-label'), attribute('href'),
      ['text', textOf(element)], attribute('placeholder'),
      ['type', isField(element) ? element.type : null],
    ].filter(([, value]) => value)
  }
  const findAll = (tag, way, value) => [...document.querySelectorAll(tag)].filter((element) => {
    if (!isShown(element)) return false
    if (way === 'text') return textOf(element) === value
    return (way === 'type' ? element.type : element.getAttribute(way)) === value
  })

  // The text of the largest part with only this one of `all` in it, such as its row in a list.
  const textAround = (element, all) => {
    const hasOther = (part) => all.some((other) => other !== element && part.contains(other))
    let part = element
    while (part.parentElement && !hasOther(part.parentElement)) part = part.parentElement
    return textOf(part)
  }

  const describe = (element) => ({
    tag: element.localName,
    ways: ways(element).map(([way, value]) => {
      const all = findAll(element.localName, way, value)
      const around = all.length > 1 ? textAround(element, all) : null
      return { way, value, around, place: all.indexOf(element), count: all.length }
    }),
  })

  const find = (target) => {
    for (const { way, value, around, place, count } of target.ways) {
      const all = findAll(target.tag, way, value)
      if (all.length === 1 && count === 1) return all[0]
      const same = all.filter((element) => textAround(element, all) === around)
      if (same.length === 1) return same[0]
      if (all.length === count && place >= 0 && isField(all[place])) return all[place]
    }
    return null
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
      return element && { target: describe(element), choices: choicesOf(element) }
    },
    // Where to click on the same element, after bringing it on screen.
    spotOf(target) {
      const element = find(target)
      if (!element) return null
      element.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
      const { left, top, width, height } = element.getBoundingClientRect()
      return { x: left + width / 2, y: top + height / 2 }
    },
    // For people and AI tools to read. What is typed in a field is left out.
    describeAt(x, y) {
      const element = at(x, y)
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
      return { elsewhere: isThere ? null : pathOf(here) + here.hash, status: loaded?.responseStatus ?? 0 }
    },
    selectedText() {
      const field = document.activeElement
      if (field?.type === 'password') return ''
      if (typeof field?.selectionStart !== 'number') return String(getSelection())
      return field.value.slice(field.selectionStart, field.selectionEnd)
    },
  }
})()

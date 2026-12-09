import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from "react"
import { createPortal } from "react-dom"
import { ChevronDown } from "lucide-react"

export interface MultiSelectOption {
  value: string
  label: string
}

interface Props {
  label: string
  options: MultiSelectOption[]
  selected: string[]
  onChange: (values: string[]) => void
}

export default function MultiSelectDropdown({ label, options, selected, onChange }: Props) {
  const [open, setOpen] = useState(false)
  const rootRef = useRef<HTMLDivElement | null>(null)
  const menuRef = useRef<HTMLDivElement | null>(null)
  const triggerRef = useRef<HTMLButtonElement | null>(null)
  const keyboardOpen = useRef(false)
  const [position, setPosition] = useState<CSSProperties>({ visibility: "hidden" })

  useLayoutEffect(() => {
    if (!open) return
    const update = () => {
      const rect = triggerRef.current?.getBoundingClientRect()
      if (!rect || !rect.width || !rect.height) { setOpen(false); return }
      const below = innerHeight - rect.bottom - 14
      const above = rect.top - 14
      const up = below < 180 && above > below
      const width = Math.min(Math.max(200, rect.width), innerWidth - 16)
      setPosition({ position: "fixed", left: Math.max(8, Math.min(rect.left, innerWidth - width - 8)),
        top: up ? "auto" : rect.bottom + 6, bottom: up ? innerHeight - rect.top + 6 : "auto",
        width, maxHeight: Math.max(60, Math.min(320, up ? above : below)), zIndex: 101 })
    }
    update()
    const focusFrame = window.requestAnimationFrame(() => {
      if (!keyboardOpen.current) return
      const first = menuRef.current?.querySelector<HTMLInputElement>("input:checked") ?? menuRef.current?.querySelector<HTMLInputElement>("input")
      first?.focus({ preventScroll: true })
    })
    window.addEventListener("resize", update)
    const onScroll = (event: Event) => { if (!menuRef.current?.contains(event.target as Node)) update() }
    window.addEventListener("scroll", onScroll, true)
    return () => { window.cancelAnimationFrame(focusFrame); window.removeEventListener("resize", update); window.removeEventListener("scroll", onScroll, true) }
  }, [open])

  useEffect(() => {
    if (!open) return
    const onPointerDown = (event: PointerEvent) => {
      if (!rootRef.current?.contains(event.target as Node) && !menuRef.current?.contains(event.target as Node)) setOpen(false)
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") { setOpen(false); triggerRef.current?.focus() }
    }
    document.addEventListener("pointerdown", onPointerDown)
    document.addEventListener("keydown", onKeyDown)
    return () => {
      document.removeEventListener("pointerdown", onPointerDown)
      document.removeEventListener("keydown", onKeyDown)
    }
  }, [open])

  const toggleValue = (value: string) =>
    onChange(selected.includes(value) ? selected.filter((item) => item !== value) : [...selected, value])

  return (
    <div ref={rootRef} className={"tr-multiselect" + (open ? " is-open" : "")}>
      <button
        ref={triggerRef}
        type="button"
        className="tr-multiselect-trigger"
        onClick={(event) => { keyboardOpen.current = event.detail === 0; setOpen((value) => !value) }}
        onKeyDown={(event) => {
          if (event.key === "ArrowDown" || event.key === "ArrowUp") { event.preventDefault(); keyboardOpen.current = true; setOpen(true) }
        }}
        aria-expanded={open}
        aria-haspopup="listbox"
      >
        <span>
          {label}
          {selected.length > 0 ? " · " + selected.length : ""}
        </span>
        <ChevronDown size={12} className="tr-multiselect-chevron" aria-hidden />
      </button>
      {open && createPortal(
        <div ref={menuRef} className="tr-multiselect-menu mp-menu" style={position} role="listbox" aria-label={label} aria-multiselectable="true"
          onKeyDown={(event) => {
            if (event.key === "Escape" || event.key === "Tab") {
              if (event.key === "Escape") { event.preventDefault(); event.stopPropagation() }
              triggerRef.current?.focus(); setOpen(false); return
            }
            const inputs = [...(menuRef.current?.querySelectorAll<HTMLInputElement>("input") ?? [])]
            const at = inputs.indexOf(document.activeElement as HTMLInputElement)
            if (["ArrowDown", "ArrowUp", "Home", "End"].includes(event.key)) {
              event.preventDefault(); event.stopPropagation()
              const next = event.key === "Home" ? 0 : event.key === "End" ? inputs.length - 1 : (at + (event.key === "ArrowDown" ? 1 : -1) + inputs.length) % inputs.length
              inputs[next]?.focus()
            }
          }}>
          <div className="mp-list">
          {options.length === 0 ? (
            <span className="tr-multiselect-empty">—</span>
          ) : (
            options.map((option) => (
              <label
                key={option.value}
                className={"tr-multiselect-option" + (selected.includes(option.value) ? " is-selected" : "")}
                role="option"
                aria-selected={selected.includes(option.value)}
              >
                <input
                  type="checkbox"
                  checked={selected.includes(option.value)}
                  onChange={() => toggleValue(option.value)}
                />
                <span>{option.label}</span>
              </label>
            ))
          )}
          </div>
        </div>, document.body
      )}
    </div>
  )
}

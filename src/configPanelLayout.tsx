import {
  Children,
  cloneElement,
  createContext,
  isValidElement,
  type ReactElement,
  type ReactNode,
  useContext,
  useLayoutEffect,
  useRef,
  useState,
} from 'react'
import { InfoCircleOutlined, RightOutlined } from '@ant-design/icons'
import { Input, InputNumber, Space, Tooltip } from 'antd'

export interface AccordionPosition {
  section?: string | null
  scrollTop?: number
}

const AccordionContext = createContext<{
  activeSection: string | null
  setActiveSection: (section: string | null) => void
  forceExpand: boolean
} | null>(null)

export function AccordionGroup({ children, position, className = '', forceExpand = false }: { children: ReactNode; position: AccordionPosition; className?: string; forceExpand?: boolean }) {
  const [activeSection, setSection] = useState(position.section ?? null)
  const scroller = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    const element = scroller.current
    if (!element) return
    element.scrollTop = position.scrollTop ?? 0
    // 较短的页面会截断偏移。用户继续滚动前，保留给下个实例的原始位置。
    let lastTop = element.scrollTop
    const rememberScroll = () => {
      const top = element.scrollTop
      if (top === lastTop || !element.clientHeight) return
      lastTop = top
      position.scrollTop = top
    }
    element.addEventListener('scroll', rememberScroll, { passive: true })
    return () => {
      rememberScroll()
      element.removeEventListener('scroll', rememberScroll)
    }
  }, [position])

  function setActiveSection(section: string | null) {
    position.section = section
    setSection(section)
  }

  return (
    <AccordionContext.Provider value={{ activeSection, setActiveSection, forceExpand }}>
      <div ref={scroller} className={`settings-accordion themed-scrollbar ${className}`}>{children}</div>
    </AccordionContext.Provider>
  )
}

export function SectionCard({ title, sectionKey = title, icon, note, children, className = '' }: { title: string; sectionKey?: string; icon?: ReactNode; note?: string; children: ReactNode; className?: string }) {
  const accordion = useContext(AccordionContext)
  const expanded = accordion?.forceExpand || !accordion || accordion.activeSection === sectionKey

  return (
    <section className={`setting-card ${expanded ? 'setting-card--expanded' : ''} ${className}`}>
      <button
        type="button"
        className="setting-card__header"
        aria-expanded={expanded}
        onClick={() => {
          if (!accordion || accordion.forceExpand) return
          accordion.setActiveSection(expanded ? null : sectionKey)
        }}
      >
        <span className="setting-card__icon">{icon}</span>
        <span>{title}</span>
        {note && <span className="setting-card__note">{note}</span>}
        {accordion && <RightOutlined className="setting-card__chevron" />}
      </button>
      {expanded && <div className="setting-card__body">{children}</div>}
    </section>
  )
}

export function Field({ label, tip, children, wide = false }: { label: string; tip?: string; children: ReactNode; wide?: boolean }) {
  return (
    <div className={`config-field ${wide ? 'config-field--wide' : ''}`}>
      <div className="config-field__label">
        <span>{label}</span>
        {tip && <Tooltip title={tip}><InfoCircleOutlined /></Tooltip>}
      </div>
      <div className="config-field__control">{children}</div>
    </div>
  )
}

export function NumberField({
  value,
  onChange,
  min = 0,
  max,
  step = 1,
  addonAfter,
  disabled = false,
}: {
  value: number
  onChange: (value: number) => void
  min?: number
  max?: number
  step?: number
  addonAfter?: string
  disabled?: boolean
}) {
  if (addonAfter) {
    return (
      <Space.Compact>
        <InputNumber disabled={disabled} value={value} min={min} max={max} step={step} onChange={(next) => onChange(next ?? min)} />
        <Input value={addonAfter} disabled style={{ width: '48px', textAlign: 'center', padding: '4px 0' }} />
      </Space.Compact>
    )
  }
  return <InputNumber disabled={disabled} value={value} min={min} max={max} step={step} onChange={(next) => onChange(next ?? min)} />
}

type SearchableElementProps = {
  children?: ReactNode
  label?: ReactNode
  note?: ReactNode
  options?: unknown
  placeholder?: ReactNode
  tip?: ReactNode
  title?: ReactNode
}

const searchablePropNames = ['label', 'note', 'options', 'placeholder', 'tip', 'title'] as const

export function normalizeSearchText(value: unknown) {
  return String(value ?? '').trim().toLocaleLowerCase()
}

function textFromSearchValue(value: unknown): string {
  if (value == null || typeof value === 'boolean') return ''
  if (typeof value === 'string' || typeof value === 'number') return String(value)
  if (Array.isArray(value)) return value.map(textFromSearchValue).join(' ')
  if (isValidElement(value)) return collectSearchText(value)
  if (typeof value === 'object') {
    return Object.values(value as Record<string, unknown>).map(textFromSearchValue).join(' ')
  }
  return ''
}

function getSearchableProps(node: ReactNode) {
  return isValidElement(node) ? node.props as SearchableElementProps : null
}

function collectOwnSearchText(node: ReactNode) {
  if (typeof node === 'string' || typeof node === 'number') return String(node)
  const props = getSearchableProps(node)
  if (!props) return ''
  return searchablePropNames.map((name) => textFromSearchValue(props[name])).join(' ')
}

function collectSearchText(node: ReactNode): string {
  if (node == null || typeof node === 'boolean') return ''
  if (typeof node === 'string' || typeof node === 'number') return String(node)
  if (Array.isArray(node)) return node.map(collectSearchText).join(' ')

  const props = getSearchableProps(node)
  if (!props) return ''

  const childText = Children.toArray(props.children).map(collectSearchText).join(' ')
  return `${collectOwnSearchText(node)} ${childText}`
}

export function hasRenderableNode(node: ReactNode): boolean {
  if (node == null || typeof node === 'boolean') return false
  if (Array.isArray(node)) return node.some(hasRenderableNode)
  return true
}

// 只在表单内容变化后提取标签、提示和选项。连续输入复用同一份搜索文本。
export function indexSearchNode(node: ReactNode): (query: string) => ReactNode {
  if (node == null || typeof node === 'boolean') return () => null
  if (typeof node === 'string' || typeof node === 'number') {
    const text = normalizeSearchText(node)
    return query => text.includes(query) ? node : null
  }
  if (Array.isArray(node)) {
    const children = Children.toArray(node).map(indexSearchNode)
    return query => {
      const filtered = children.map(match => match(query)).filter(hasRenderableNode)
      return filtered.length ? filtered : null
    }
  }
  if (!isValidElement(node)) return () => null

  const props = node.props as SearchableElementProps
  if (node.type === Field) {
    const text = normalizeSearchText(collectSearchText(node))
    return query => text.includes(query) ? node : null
  }
  const text = normalizeSearchText(collectOwnSearchText(node))
  const matchChildren = indexSearchNode(props.children)
  return query => {
    const ownMatches = text.includes(query)
    if (node.type === SectionCard && ownMatches) return node
    const filtered = matchChildren(query)
    if (hasRenderableNode(filtered)) {
      return cloneElement(node as ReactElement<SearchableElementProps>, undefined, filtered)
    }
    return ownMatches ? node : null
  }
}

import { memo, useCallback, useLayoutEffect, type Dispatch, type SetStateAction, useMemo, useRef, useState } from 'react'
import { DeleteOutlined, PlusOutlined, SearchOutlined } from '@ant-design/icons'
import { type SelectProps, Button, Empty, Input, InputNumber, Pagination, Select, Switch, Tag, Typography } from 'antd'
import { normalizeSearchText } from './configPanelLayout'
import type { GlobalSettings, ItemStackOverride } from './types'

const { Paragraph } = Typography
const PAGE_SIZE = 25
const ROW_HEIGHT = 92
const VIEW_HEIGHT = 360
const VISIBLE_ROWS = Math.ceil(VIEW_HEIGHT / ROW_HEIGHT) + 1

type AppLanguage = GlobalSettings['language']

function buildItemStackOverridePreview(override: ItemStackOverride, placeholder: string) {
  const itemClassString = override.itemClassString.trim()
  if (!itemClassString) return placeholder

  const maxItemQuantity = Math.max(1, Math.trunc(override.maxItemQuantity || 1))
  const ignoreMultiplier = override.ignoreMultiplier ? 'True' : 'False'
  return 'ConfigOverrideItemMaxQuantity=(ItemClassString="' + itemClassString + '",Quantity=(MaxItemQuantity=' + maxItemQuantity + ',bIgnoreMultiplier=' + ignoreMultiplier + '))'
}

interface ItemStackOverrideEditorProps {
  catalog: typeof import('./itemStackCatalog')
  language: AppLanguage
  overrides: ItemStackOverride[]
  onChange: (next: ItemStackOverride[]) => void
}

interface OverrideRowProps extends Pick<ItemStackOverrideEditorProps, 'catalog' | 'language'> {
  index: number
  override: ItemStackOverride
  options: SelectProps<string>['options']
  setOpenRow: Dispatch<SetStateAction<number | null>>
  onEdit: (index: number, patch: Partial<ItemStackOverride> | null) => void
}

const OverrideRow = memo(function OverrideRow({
  index, override, language, catalog, options, setOpenRow, onEdit,
}: OverrideRowProps) {
  const { stackableItemsByClass, getItemStackItemCategory, formatStackableItemOptionLabel } = catalog
  const itemStackText = catalog.itemStackLanguageText[language]
  const selectedItem = stackableItemsByClass.get(override.itemClassString)
  const selectedItemCategory = selectedItem ? getItemStackItemCategory(selectedItem, language) : ''
  const preview = buildItemStackOverridePreview(override, itemStackText.previewPlaceholder)
  return (
    <tr data-index={index} style={{ height: ROW_HEIGHT }}>
      <td className="item-stack-editor-table__item">
        <Select<string>
          showSearch
          className="item-stack-select"
          value={override.itemClassString || undefined}
          placeholder="搜索物品名称、分类或 ItemClassString"
          onOpenChange={open => setOpenRow(current => open ? index : (current === index ? null : current))}
          options={options ?? (selectedItem ? [{
            value: selectedItem.classString,
            label: formatStackableItemOptionLabel(selectedItem, language),
          }] : [])}
          optionFilterProp="searchText"
          popupMatchSelectWidth={440}
          onChange={value => onEdit(index, {
            itemClassString: value,
            maxItemQuantity: stackableItemsByClass.get(value)?.defaultStackSize ?? override.maxItemQuantity,
          })}
        />
        {selectedItem && (
          <div className="item-stack-row-meta">
            {itemStackText.defaultStackMeta(selectedItem.defaultStackSize, selectedItemCategory)}
          </div>
        )}
      </td>
      <td>
        <InputNumber
          className="item-stack-quantity-input"
          value={override.maxItemQuantity}
          min={1}
          max={1000000}
          step={10}
          onChange={(value) => {
            const nextValue = Number(value ?? 1)
            onEdit(index, { maxItemQuantity: Math.max(1, Math.trunc(Number.isFinite(nextValue) ? nextValue : 1)) })
          }}
        />
      </td>
      <td>
        <Switch checked={override.ignoreMultiplier} checkedChildren="是" unCheckedChildren="否" onChange={(value) => onEdit(index, { ignoreMultiplier: value })} />
      </td>
      <td>
        <div className="code-preview code-preview--single item-stack-preview">{preview}</div>
      </td>
      <td>
        <Button danger size="small" icon={<DeleteOutlined />} onClick={() => onEdit(index, null)}>
          删除
        </Button>
      </td>
    </tr>
  )
})

export default memo(function ItemStackOverrideEditor({
  catalog,
  language,
  overrides,
  onChange,
}: ItemStackOverrideEditorProps) {
  const [search, setSearch] = useState('')
  const [page, setPage] = useState(1)
  const table = useRef<HTMLDivElement>(null)
  const scrollToAdded = useRef(false)
  const [firstRow, setFirstRow] = useState(0)
  const [focusedRow, setFocusedRow] = useState<number | null>(null)
  const { stackableItemsByClass, formatStackableItemOptionLabel, getItemStackItemLabel, getItemStackItemCategory } = catalog
  const itemStackText = catalog.itemStackLanguageText[language]

  const [openRow, setOpenRow] = useState<number | null>(null)

  const usedItemStackClassStrings = useMemo(() => new Set(
    overrides.map((override) => override.itemClassString.trim()).filter(Boolean)
  ), [overrides])

  const currentClassString = openRow === null ? undefined : overrides[openRow]?.itemClassString
  const dropdownOptions = useMemo(() => {
    if (currentClassString === undefined) return []
    return Array.from(stackableItemsByClass.values(), item => {
      const label = formatStackableItemOptionLabel(item, language)
      const existsInOtherOverride = item.classString !== currentClassString && usedItemStackClassStrings.has(item.classString)
      return {
        value: item.classString,
        searchText: [
          getItemStackItemLabel(item, language), item.label, item.classString,
          getItemStackItemCategory(item, language), item.category,
        ].join(' '),
        label: existsInOtherOverride ? (
          <span className="item-stack-select-option item-stack-select-option--exists">
            <span>{label}</span>
            <Tag color="warning">已存在</Tag>
          </span>
        ) : label,
        disabled: existsInOtherOverride,
      }
    })
  }, [currentClassString, formatStackableItemOptionLabel, getItemStackItemCategory, getItemStackItemLabel, language, stackableItemsByClass, usedItemStackClassStrings])

  const latest = useRef(overrides)
  useLayoutEffect(() => { latest.current = overrides }, [overrides])
  const editRow = useCallback((index: number, patch: Partial<ItemStackOverride> | null) => {
    const items = latest.current
    if (!patch) {
      setOpenRow(null)
      onChange(items.filter((_, i) => i !== index))
      return
    }
    if (patch.itemClassString && items.some((item, i) => i !== index && item.itemClassString === patch.itemClassString)) return
    onChange(items.map((item, i) => i === index ? { ...item, ...patch } : item))
  }, [onChange])

  const addOverride = () => {
    setSearch('')
    setOpenRow(null)
    setPage(Math.floor(overrides.length / PAGE_SIZE) + 1)
    scrollToAdded.current = true
    onChange([
      ...overrides,
      { itemClassString: '', maxItemQuantity: 100, ignoreMultiplier: true },
    ])
  }

  const normalizedSearch = normalizeSearchText(search)
  // 搜索与去重覆盖完整草稿，分页只改变挂载的控件，写回始终使用原始索引。
  const indices = useMemo(() => {
    const all = overrides.map((_, index) => index)
    if (!normalizedSearch) return all
    return all.filter(index => {
      const override = overrides[index]
      const item = stackableItemsByClass.get(override.itemClassString)
      return normalizeSearchText([
        item ? getItemStackItemLabel(item, language) : itemStackText.unselectedItem,
        item?.label, item ? getItemStackItemCategory(item, language) : '', item?.category,
        override.itemClassString, override.maxItemQuantity,
        buildItemStackOverridePreview(override, itemStackText.previewPlaceholder),
      ].join(' ')).includes(normalizedSearch)
    })
  }, [overrides, normalizedSearch, stackableItemsByClass, language, itemStackText, getItemStackItemLabel, getItemStackItemCategory])
  const currentPage = Math.min(page, Math.max(1, Math.ceil(indices.length / PAGE_SIZE)))
  const start = (currentPage - 1) * PAGE_SIZE
  const rows = indices.slice(start, start + PAGE_SIZE)

  useLayoutEffect(() => {
    if (page !== currentPage) setPage(currentPage)
    if (table.current) table.current.scrollTop = 0
    setFirstRow(0)
  }, [currentPage, page, search])
  useLayoutEffect(() => {
    if (scrollToAdded.current && table.current) {
      table.current.scrollTop = table.current.scrollHeight
      setFirstRow(Math.floor(table.current.scrollTop / ROW_HEIGHT))
    }
    scrollToAdded.current = false
  }, [overrides.length])

  return (
    <>
      <div className="item-stack-modal__intro">
        <Paragraph type="secondary">
          修改会自动保存到当前实例，写入 Game.ini 的 ConfigOverrideItemMaxQuantity。每次打开都会同步展示已有覆盖。
        </Paragraph>
      </div>
      <div className="item-stack-modal__toolbar">
        <Input
          allowClear
          aria-label="搜索已有物品覆盖"
          placeholder="搜索已有覆盖：物品名称、分类、ItemClassString 或数量"
          prefix={<SearchOutlined />}
          value={search}
          onChange={(event) => {
            setOpenRow(null)
            setPage(1)
            setSearch(event.target.value)
          }}
        />
        <Button
          type="primary"
          icon={<PlusOutlined />}
          onClick={addOverride}
        >
          添加物品覆盖
        </Button>
      </div>
      <div className="item-stack-modal__meta">
        <span>共 {overrides.length} 条覆盖{normalizedSearch && `，匹配 ${indices.length} 条`}</span>
        <span>已有覆盖的物品会在选择列表中禁用，并标识“已存在”。</span>
      </div>
      {overrides.length === 0 ? (
        <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="尚未添加物品覆盖">
          <Button type="primary" icon={<PlusOutlined />} onClick={addOverride}>立即添加</Button>
        </Empty>
      ) : rows.length === 0 ? (
        <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="没有匹配的物品覆盖">
          <Button onClick={() => setSearch('')}>清空搜索</Button>
        </Empty>
      ) : (
        <div className="item-stack-editor-table-wrap" ref={table} style={{ height: VIEW_HEIGHT }}
          onScroll={event => setFirstRow(Math.floor(event.currentTarget.scrollTop / ROW_HEIGHT))}
          onFocusCapture={event => {
            const row = event.target.closest('tr')
            if (row?.dataset.index) setFocusedRow(Number(row.dataset.index))
          }}
          onBlurCapture={() => setFocusedRow(null)}
        >
          <table className="item-stack-editor-table">
            <thead>
              <tr>
                <th>物品</th>
                <th>最大叠加数量</th>
                <th>忽略全局倍率</th>
                <th>配置预览</th>
                <th>操作</th>
              </tr>
            </thead>
            <tbody>
              {rows.map((index, position) => {
                // 预留相邻行用于键盘导航。滚动时保留正在输入或展开选择器的行。
                if ((position < firstRow - 1 || position > firstRow + VISIBLE_ROWS)
                  && index !== focusedRow && index !== openRow) {
                  return <tr key={index} aria-hidden="true" style={{ height: ROW_HEIGHT }}><td colSpan={5} /></tr>
                }
                return <OverrideRow key={index} index={index} override={overrides[index]}
                  language={language} catalog={catalog} onEdit={editRow} setOpenRow={setOpenRow}
                  options={openRow === index ? dropdownOptions : undefined} />
              })}
            </tbody>
          </table>
        </div>
      )}
      {indices.length > PAGE_SIZE && (
        <Pagination size="small" current={currentPage} total={indices.length}
          pageSize={PAGE_SIZE} showSizeChanger={false} onChange={next => {
            setOpenRow(null)
            setPage(next)
          }} />
      )}
    </>
  )
})

import { useEffect, useMemo, useState, type MouseEvent } from 'react'
import { BugOutlined, LinkOutlined, PlusOutlined, SearchOutlined } from '@ant-design/icons'
import { Alert, Avatar, Button, Checkbox, Empty, Input, Modal, Pagination, Spin, Tag, Tooltip, Typography, message } from 'antd'
import { searchCurseForgeMods } from './backendApi'
import { openExternalLink } from './externalLinks'
import ManualModDialog from './ManualModDialog'
import type { CurseForgeModSearchResult, CurseForgeModSummary, ModInfo } from './types'

const { Text } = Typography
const downloadCountFormat = new Intl.NumberFormat('zh-CN', { notation: 'compact', maximumFractionDigits: 1 })
const modDateFormat = new Intl.DateTimeFormat('zh-CN', { year: 'numeric', month: '2-digit', day: '2-digit' })

const CURSEFORGE_PAGE_SIZE = 20
const EMPTY_CURSEFORGE_RESULT: CurseForgeModSearchResult = { items: [], totalCount: 0 }

function formatDownloadCount(value: number) {
  return downloadCountFormat.format(value)
}

function formatModDate(value: string) {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return '未知时间'
  return modDateFormat.format(date)
}

interface AddModDialogProps {
  existingIds: ReadonlySet<string>
  onAdd: (items: ModInfo[]) => void
  onCancel: () => void
}

export default function AddModDialog({ catalog, ...props }: AddModDialogProps & { catalog: boolean }) {
  if (catalog) return <CatalogDialog {...props} />
  return <ManualModDialog existingIds={props.existingIds} onCancel={props.onCancel}
    onAdd={ids => props.onAdd(ids.map(id => ({ id, name: `MOD ${id}`, version: '等待检测', size: '未知大小' })))} />
}

function CatalogDialog({ existingIds: existingModIds, onAdd, onCancel }: AddModDialogProps) {
  const [messageApi, contextHolder] = message.useMessage()
  const [modSearch, setModSearch] = useState('')
  const [modSearchPage, setModSearchPage] = useState(1)
  const [modCatalog, setModCatalog] = useState<CurseForgeModSearchResult>(EMPTY_CURSEFORGE_RESULT)
  const [modCatalogLoading, setModCatalogLoading] = useState(false)
  const [modCatalogError, setModCatalogError] = useState('')
  const [modCatalogReload, setModCatalogReload] = useState(0)
  const [selectedCatalogMods, setSelectedCatalogMods] = useState<CurseForgeModSummary[]>([])
  const selectedCatalogModIds = useMemo(
    () => new Set(selectedCatalogMods.map((mod) => mod.id)),
    [selectedCatalogMods],
  )
  const selectableCatalogMods = modCatalog.items.filter((mod) => !existingModIds.has(mod.id))
  const selectedOnCurrentPage = selectableCatalogMods.filter((mod) => selectedCatalogModIds.has(mod.id)).length
  const allCurrentPageSelected = selectableCatalogMods.length > 0
    && selectedOnCurrentPage === selectableCatalogMods.length

  const handleExternalLinkClick = (event: MouseEvent<HTMLElement>, url: string) => {
    event.preventDefault()
    void openExternalLink(url).catch((error) => {
      void messageApi.error(`无法打开外部链接：${String(error)}`)
    })
  }

  useEffect(() => {
    let cancelled = false
    setModCatalogLoading(true)
    setModCatalogError('')
    const timer = window.setTimeout(() => {
      void searchCurseForgeMods(
        modSearch.trim(),
        (modSearchPage - 1) * CURSEFORGE_PAGE_SIZE,
        CURSEFORGE_PAGE_SIZE,
      ).then((result) => {
        if (cancelled) return
        setModCatalog(result)
      }).catch((error) => {
        if (cancelled) return
        setModCatalog(EMPTY_CURSEFORGE_RESULT)
        setModCatalogError(String(error))
      }).finally(() => {
        if (!cancelled) setModCatalogLoading(false)
      })
    }, modSearch.trim() ? 350 : 0)

    return () => {
      cancelled = true
      window.clearTimeout(timer)
    }
  }, [modCatalogReload, modSearch, modSearchPage])

  const toggleCatalogMod = (item: CurseForgeModSummary) => {
    if (existingModIds.has(item.id)) return
    setSelectedCatalogMods((current) => current.some((mod) => mod.id === item.id)
      ? current.filter((mod) => mod.id !== item.id)
      : [...current, item])
  }

  const toggleCurrentCatalogPage = () => {
    const currentPageIds = new Set(selectableCatalogMods.map((mod) => mod.id))
    if (allCurrentPageSelected) {
      setSelectedCatalogMods((current) => current.filter((mod) => !currentPageIds.has(mod.id)))
      return
    }
    setSelectedCatalogMods((current) => {
      const selectedIds = new Set(current.map((mod) => mod.id))
      return [...current, ...selectableCatalogMods.filter((mod) => !selectedIds.has(mod.id))]
    })
  }

  function addSelected() {
    const items = selectedCatalogMods.filter(item => !existingModIds.has(item.id))
    if (items.length) onAdd(items.map(({ id, name, version, size }) => ({ id, name, version, size })))
  }

  return (
    <>
      {contextHolder}
      <Modal
        className="curseforge-mod-dialog"
        centered
        open
        title={(
          <div className="curseforge-mod-dialog__title">
            <BugOutlined />
            <span>添加 CurseForge MOD</span>
            <Tag color="blue">ARK: Survival Ascended</Tag>
          </div>
        )}
        width={860}
        onCancel={onCancel}
        footer={[
          <Button key="cancel" onClick={onCancel}>取消</Button>,
          <Button
            key="add"
            type="primary"
            icon={<PlusOutlined />}
            disabled={selectedCatalogMods.length === 0}
            onClick={addSelected}
          >
            添加 {selectedCatalogMods.length > 0 ? `${selectedCatalogMods.length} 个 MOD` : '所选 MOD'}
          </Button>,
        ]}
      >
        <div className="curseforge-mod-dialog__body">
          <Input
            allowClear
            autoFocus
            aria-label="搜索 CurseForge MOD"
            size="large"
            prefix={<SearchOutlined />}
            placeholder="搜索 MOD 名称或关键词"
            value={modSearch}
            onChange={(event) => {
              setModSearch(event.target.value)
              setModSearchPage(1)
            }}
          />

          <div className="curseforge-mod-dialog__toolbar">
            <Checkbox
              checked={allCurrentPageSelected}
              disabled={selectableCatalogMods.length === 0}
              indeterminate={selectedOnCurrentPage > 0 && !allCurrentPageSelected}
              onChange={toggleCurrentCatalogPage}
            >
              选择当前页
            </Checkbox>
            <Text type="secondary">
              已选 {selectedCatalogMods.length} 个 · 共 {modCatalog.totalCount.toLocaleString('zh-CN')} 个结果
            </Text>
          </div>

          <div className="curseforge-mod-dialog__results" aria-busy={modCatalogLoading}>
            {modCatalogError ? (
              <Alert
                showIcon
                type="error"
                title="无法加载 CurseForge 官方 MOD"
                description={modCatalogError}
                action={<Button size="small" onClick={() => setModCatalogReload((value) => value + 1)}>重试</Button>}
              />
            ) : modCatalogLoading && modCatalog.items.length === 0 ? (
              <div className="curseforge-mod-dialog__loading"><Spin /><Text type="secondary">正在获取官方 MOD 数据</Text></div>
            ) : modCatalog.items.length === 0 ? (
              <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description={modSearch.trim() ? '没有找到匹配的 MOD' : '官方目录暂无可用 MOD'} />
            ) : (
              <div className="curseforge-catalog-list" role="list">
                {modCatalog.items.map((item) => {
                  const alreadyAdded = existingModIds.has(item.id)
                  const selected = selectedCatalogModIds.has(item.id)
                  return (
                    <div
                      className={`curseforge-catalog-item${selected ? ' curseforge-catalog-item--selected' : ''}${alreadyAdded ? ' curseforge-catalog-item--disabled' : ''}`}
                      key={item.id}
                      role="listitem"
                    >
                      <Checkbox
                        aria-label={`选择 ${item.name}`}
                        checked={alreadyAdded || selected}
                        disabled={alreadyAdded}
                        onChange={() => toggleCatalogMod(item)}
                      />
                      <Avatar
                        className="curseforge-catalog-item__image"
                        shape="square"
                        size={52}
                        src={item.thumbnailUrl ?? undefined}
                        icon={<BugOutlined />}
                      />
                      <div className="curseforge-catalog-item__content">
                        <div className="curseforge-catalog-item__heading">
                          <strong title={item.name}>{item.name}</strong>
                          {alreadyAdded && <Tag>已添加</Tag>}
                        </div>
                        <p title={item.summary}>{item.summary || '暂无简介'}</p>
                        <div className="curseforge-catalog-item__meta">
                          <span>{item.author}</span>
                          <span>ID {item.id}</span>
                          <span>{formatDownloadCount(item.downloadCount)} 次下载</span>
                          <span>更新于 {formatModDate(item.dateModified)}</span>
                        </div>
                      </div>
                      <div className="curseforge-catalog-item__release">
                        <strong title={item.version}>{item.version}</strong>
                        <span>{item.size}</span>
                        <Tooltip title="在 CurseForge 查看">
                          <Button
                            aria-label={`在 CurseForge 查看 ${item.name}`}
                            type="text"
                            size="small"
                            icon={<LinkOutlined />}
                            href={item.websiteUrl}
                            target="_blank"
                            onClick={(event) => handleExternalLinkClick(event, item.websiteUrl)}
                          />
                        </Tooltip>
                      </div>
                    </div>
                  )
                })}
              </div>
            )}
            {modCatalogLoading && modCatalog.items.length > 0 && (
              <div className="curseforge-mod-dialog__loading-overlay"><Spin size="small" /></div>
            )}
          </div>

          {modCatalog.totalCount > CURSEFORGE_PAGE_SIZE && !modCatalogError && (
            <Pagination
              align="center"
              current={modSearchPage}
              pageSize={CURSEFORGE_PAGE_SIZE}
              showSizeChanger={false}
              total={Math.min(modCatalog.totalCount, 10_000)}
              onChange={setModSearchPage}
            />
          )}
        </div>
      </Modal>
    </>
  )
}

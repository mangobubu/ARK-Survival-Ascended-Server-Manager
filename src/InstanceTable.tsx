import { lazy, memo, Suspense, type Key, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import {
  ApiOutlined,
  AppstoreAddOutlined,
  CloudDownloadOutlined,
  CodeOutlined,
  CopyOutlined,
  DatabaseOutlined,
  DeleteOutlined,
  EditOutlined,
  EllipsisOutlined,
  FolderOpenOutlined,
  PlayCircleFilled,
  PlusOutlined,
  ReloadOutlined,
  StopFilled,
} from '@ant-design/icons'
import { Button, Dropdown, Empty, Progress, Space, Table, Tag, Tooltip } from 'antd'
import type { MenuProps } from 'antd'
import type { ColumnsType } from 'antd/es/table'
import {
  instanceStopAction,
  isInstanceInactive,
  formatServerVersion,
  serverApiAction,
  statusMeta,
} from './appShell'
import { getOfficialServerVersion } from './backendApi'
import { getInstanceMapDisplay } from './data'
import { formatBytes } from './formatBytes'
import { InstanceJobProgress, isActiveJobProgress } from './jobProgressView'
import type { GlobalSettings, JobProgress, ServerInstance, ServerStatus } from './types'

const ApiPluginManager = lazy(() => import('./ApiPluginManager'))
const DuplicateInstanceDialog = lazy(() => import('./DuplicateInstanceDialog'))

interface InstanceTableProps {
  instances: ServerInstance[]
  language: GlobalSettings['language']
  selectedId: string
  selectedRows: Key[]
  jobProgress: Record<string, JobProgress>
  batchMenu: MenuProps
  onAddInstance: () => void
  onRefreshStatus: () => void
  onSelectedRowsChange: (keys: Key[]) => void
  onSelectInstance: (id: string) => void
  onStartInstance: (item: ServerInstance) => void
  onStopInstance: (item: ServerInstance) => void
  onInstallInstance: (item: ServerInstance) => void
  onDeployApi: (item: ServerInstance) => void
  onCreateBackup: (item: ServerInstance) => void
  onOpenDirectory: (item: ServerInstance) => void
  onOpenRcon: (item: ServerInstance) => void
  onDeleteInstance: (item: ServerInstance) => void
}

export default memo(function InstanceTable({
  instances,
  language,
  selectedId,
  selectedRows,
  jobProgress,
  batchMenu,
  onAddInstance,
  onRefreshStatus,
  onSelectedRowsChange,
  onSelectInstance,
  onStartInstance,
  onStopInstance,
  onInstallInstance,
  onDeployApi,
  onCreateBackup,
  onOpenDirectory,
  onOpenRcon,
  onDeleteInstance,
}: InstanceTableProps) {
  const hasInstances = instances.length > 0
  const [pluginInstanceId, setPluginInstanceId] = useState<string | null>(null)
  const [duplicateSourceId, setDuplicateSourceId] = useState<string | null>(null)
  const duplicateSource = instances.find(item => item.id === duplicateSourceId)
  const pluginInstance = instances.find(item => item.id === pluginInstanceId && item.serverApiInstalled)
  const [official, setOfficial] = useState({ version: '', unavailable: false })
  const versionRequestInFlight = useRef(false)
  const refreshOfficialVersion = useCallback(async () => {
    if (versionRequestInFlight.current || !hasInstances) return
    versionRequestInFlight.current = true
    try {
      const version = await getOfficialServerVersion()
      setOfficial({ version, unavailable: false })
    } catch {
      setOfficial((last) => ({ ...last, unavailable: true }))
    } finally {
      versionRequestInFlight.current = false
    }
  }, [hasInstances])

  useEffect(() => {
    if (!hasInstances) return
    void refreshOfficialVersion()
    const timer = window.setInterval(refreshOfficialVersion, 60_000)
    return () => window.clearInterval(timer)
  }, [hasInstances, refreshOfficialVersion])

  const officialLabel = official.version
    ? official.version + (official.unavailable ? '（缓存）' : '')
    : (official.unavailable ? '暂不可用' : '查询中')
  const highlightOfficialVersion = Boolean(official.version) && !official.unavailable
  const nameCollator = useMemo(() => new Intl.Collator(language, { numeric: true, sensitivity: 'base' }), [language])

  const columns: ColumnsType<ServerInstance> = useMemo(() => [
    {
      title: '实例名称',
      dataIndex: 'name',
      width: 112,
      sorter: (a, b) => nameCollator.compare(a.name, b.name),
      render: (name: string, item) => <div className="instance-name"><span className="instance-node"><span /><span /><span /></span><strong>{name}</strong>{item.id === selectedId && <span className="selected-dot" />}</div>,
    },
    {
      title: '地图', dataIndex: 'map', width: 118,
      render: (_, instance) => {
        const { name, glyph } = getInstanceMapDisplay(instance, language)
        return <span className="map-name"><b>{glyph}</b>{name}</span>
      },
    },
    { title: '模式', dataIndex: 'mode', width: 48 },
    {
      title: '状态',
      dataIndex: 'status',
      width: 86,
      render: (status: ServerStatus) => {
        const meta = statusMeta(status)
        return <Tag color={meta.color}>{meta.text}</Tag>
      },
    },
    {
      title: '服务端版本（本机 / 官方）',
      dataIndex: 'serverVersion',
      width: 158,
      render: (_, item) => {
        const installed = formatServerVersion(item.serverVersion, item.versionState)
        const apiVersion = item.serverApiVersion ? formatServerVersion(item.serverApiVersion) : '版本未识别'
        return (
          <div className="mono-text">
            <div title={`本机：${installed} / 官方：${officialLabel}`}>
              {installed} / <span className={highlightOfficialVersion ? 'official-server-version' : undefined}>{officialLabel}</span>
            </div>
            {item.serverApiInstalled && (
              <div className="instance-api-version" title={`ASA Server API ${apiVersion}`}>API {apiVersion}</div>
            )}
          </div>
        )
      },
    },
    {
      title: '游戏端口',
      dataIndex: 'gamePort',
      width: 96,
      sorter: (a, b) => a.gamePort - b.gamePort,
      render: (port: number) => <span className="mono-text">{port}</span>,
    },
    {
      title: <span title="服务端游戏进程当前占用的物理内存（工作集）">内存占用</span>,
      dataIndex: 'memoryUsageBytes',
      width: 94,
      sorter: (a, b) => (a.memoryUsageBytes ?? -1) - (b.memoryUsageBytes ?? -1),
      render: (bytes: ServerInstance['memoryUsageBytes']) => <span className="mono-text">{formatBytes(bytes)}</span>,
    },
    {
      title: '玩家数 / 上限',
      dataIndex: 'players',
      width: 108,
      sorter: (a, b) => a.players - b.players,
      render: (_, item) => <div className="player-cell"><span>{item.players} / {item.maxPlayers}</span><Progress percent={item.maxPlayers > 0 ? item.players / item.maxPlayers * 100 : 0} showInfo={false} size="small" strokeColor="#16cc79" railColor="#152838" /></div>,
    },
    {
      title: '操作',
      width: 108,
      render: (_, item) => (
        <Space.Compact>
          <Tooltip title="启动"><Button size="small" type="text" icon={<PlayCircleFilled />} disabled={!isInstanceInactive(item.status)} onClick={(event) => { event.stopPropagation(); onStartInstance(item) }} /></Tooltip>
          <Tooltip title={instanceStopAction(item.status) === 'cancelUpdate' ? '取消安装/更新' : '停止'}><Button size="small" type="text" icon={<StopFilled />} danger={item.status === 'running'} disabled={!instanceStopAction(item.status)} onClick={(event) => { event.stopPropagation(); onStopInstance(item) }} /></Tooltip>
          <Dropdown
            menu={{
              items: [
                { key: 'install', label: '安装/更新', icon: <CloudDownloadOutlined />, disabled: !isInstanceInactive(item.status) },
                { key: 'deploy-api', label: serverApiAction(item), icon: <ApiOutlined />, disabled: !isInstanceInactive(item.status), title: isInstanceInactive(item.status) ? undefined : `请先停止实例再${serverApiAction(item)}` },
                ...(item.serverApiInstalled ? [{ key: 'api-plugins', label: 'API 插件管理', icon: <AppstoreAddOutlined /> }] : []),
                { key: 'backup', label: '创建备份', icon: <DatabaseOutlined /> },
                { key: 'folder', label: '打开目录', icon: <FolderOpenOutlined /> },
                { key: 'rcon', label: 'RCON管理', icon: <CodeOutlined /> },
                { key: 'edit', label: '编辑实例', icon: <EditOutlined /> },
                { key: 'duplicate', label: '复制实例', icon: <CopyOutlined /> },
                { key: 'delete', label: '删除实例', icon: <DeleteOutlined />, danger: true, disabled: !isInstanceInactive(item.status) },
              ],
              onClick: ({ key }) => {
                if (key === 'install') onInstallInstance(item)
                if (key === 'deploy-api') onDeployApi(item)
                if (key === 'api-plugins') setPluginInstanceId(item.id)
                if (key === 'backup') onCreateBackup(item)
                if (key === 'folder') onOpenDirectory(item)
                if (key === 'rcon') onOpenRcon(item)
                if (key === 'edit') onSelectInstance(item.id)
                if (key === 'duplicate') setDuplicateSourceId(item.id)
                if (key === 'delete') onDeleteInstance(item)
              },
            }}
            trigger={['click']}
          >
            <Button size="small" type="text" aria-label={`${item.name} 更多操作`} icon={<EllipsisOutlined />} onClick={(event) => event.stopPropagation()} />
          </Dropdown>
        </Space.Compact>
      ),
    },
  ], [
    highlightOfficialVersion,
    language,
    nameCollator,
    officialLabel,
    onCreateBackup,
    onDeleteInstance,
    onDeployApi,
    onInstallInstance,
    onOpenDirectory,
    onOpenRcon,
    onSelectInstance,
    onStartInstance,
    onStopInstance,
    selectedId,
  ])

  const activeProgressIds = useMemo(
    () => instances
      .filter((item) => item.status === 'updating' && isActiveJobProgress(jobProgress[item.id]))
      .map((item) => item.id),
    [instances, jobProgress],
  )

  return (
    <section className="surface instance-list-card">
      <div className="surface__title">
        <span>服务器实例列表</span>
        <Space size={8}>
          <Button size="small" icon={<PlusOutlined />} onClick={onAddInstance}>添加实例</Button>
          <Dropdown menu={batchMenu} disabled={selectedRows.length === 0}>
            <Button size="small" icon={<AppstoreAddOutlined />}>批量操作</Button>
          </Dropdown>
          <Button size="small" icon={<ReloadOutlined />} onClick={() => {
            void refreshOfficialVersion()
            onRefreshStatus()
          }}>刷新列表</Button>
        </Space>
      </div>
      <Table
        rowKey="id"
        columns={columns}
        dataSource={instances}
        sortDirections={['ascend', 'descend', 'ascend']}
        locale={{ emptyText: <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="尚未创建服务器实例" /> }}
        pagination={false}
        size="small"
        tableLayout="fixed"
        sticky
        expandable={{
          expandedRowKeys: activeProgressIds,
          expandedRowRender: (item) => <InstanceJobProgress progress={jobProgress[item.id]} />,
          rowExpandable: (item) => isActiveJobProgress(jobProgress[item.id]),
          showExpandColumn: false,
        }}
        rowSelection={{
          selectedRowKeys: selectedRows,
          onChange: onSelectedRowsChange,
          columnWidth: 36,
          onCell: () => ({ onClick: (event) => event.stopPropagation() }),
        }}
        onRow={(item) => ({
          'data-status': item.status,
          onClick: () => onSelectInstance(item.id),
        })}
        rowClassName={(item) => item.id === selectedId ? 'selected-instance-row' : ''}
      />
      {pluginInstance && <Suspense fallback={null}>
        <ApiPluginManager key={pluginInstance.id} instance={pluginInstance} onClose={() => setPluginInstanceId(null)} />
      </Suspense>}
      {duplicateSource && <Suspense fallback={null}>
        <DuplicateInstanceDialog key={duplicateSource.id} source={duplicateSource} onClose={() => setDuplicateSourceId(null)} />
      </Suspense>}
    </section>
  )
})

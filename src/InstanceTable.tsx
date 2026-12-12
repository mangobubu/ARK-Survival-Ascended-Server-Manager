import { createContext, lazy, memo, Suspense, type Key, useCallback, useContext, useLayoutEffect, useMemo, useRef, useState } from 'react'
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
  serverApiAction,
  statusMeta,
} from './appShell'
import { ServerVersionCell, useServerVersions } from './ServerVersionCell'
import { getInstanceMapDisplay } from './data'
import { formatBytes } from './formatBytes'
import { InstanceJobProgress, isActiveJobProgress } from './jobProgressView'
import type { GlobalSettings, JobProgress, ServerInstance, ServerStatus } from './types'

const ApiPluginManager = lazy(() => import('./ApiPluginManager'))
const DuplicateInstanceDialog = lazy(() => import('./DuplicateInstanceDialog'))
const VIRTUAL_TABLE_THRESHOLD = 40

interface InstanceTableProps {
  instances: ServerInstance[]
  steamCmdPath: string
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

const InstanceActions = memo(function InstanceActions({
  id, name, status, serverApiInstalled, onAction,
}: Pick<ServerInstance, 'id' | 'name' | 'status' | 'serverApiInstalled'> & {
  onAction: (id: string, key: string) => void
}) {
  const inactive = isInstanceInactive(status)
  const stopAction = instanceStopAction(status)
  const apiAction = serverApiAction({ serverApiInstalled })
  return (
    <Space.Compact>
      <Tooltip title="启动"><Button size="small" type="text" icon={<PlayCircleFilled />} disabled={!inactive} onClick={(event) => { event.stopPropagation(); onAction(id, 'start') }} /></Tooltip>
      <Tooltip title={stopAction === 'cancelUpdate' ? '取消安装/更新' : '停止'}><Button size="small" type="text" icon={<StopFilled />} danger={status === 'running'} disabled={!stopAction} onClick={(event) => { event.stopPropagation(); onAction(id, 'stop') }} /></Tooltip>
      <Dropdown
        menu={{
          items: [
            { key: 'install', label: '安装/更新', icon: <CloudDownloadOutlined />, disabled: !inactive },
            { key: 'deploy-api', label: apiAction, icon: <ApiOutlined />, disabled: !inactive, title: inactive ? undefined : `请先停止实例再${apiAction}` },
            ...(serverApiInstalled ? [{ key: 'api-plugins', label: 'API 插件管理', icon: <AppstoreAddOutlined /> }] : []),
            { key: 'backup', label: '创建备份', icon: <DatabaseOutlined /> },
            { key: 'folder', label: '打开目录', icon: <FolderOpenOutlined /> },
            { key: 'rcon', label: 'RCON管理', icon: <CodeOutlined /> },
            { key: 'edit', label: '编辑实例', icon: <EditOutlined /> },
            { key: 'duplicate', label: '复制实例', icon: <CopyOutlined /> },
            { key: 'delete', label: '删除实例', icon: <DeleteOutlined />, danger: true, disabled: !inactive },
          ],
          onClick: ({ key }) => onAction(id, key),
        }}
        trigger={['click']}
      >
        <Button size="small" type="text" aria-label={`${name} 更多操作`} icon={<EllipsisOutlined />} onClick={(event) => event.stopPropagation()} />
      </Dropdown>
    </Space.Compact>
  )
})

// 只有进入或退出进度展示时才更新展开行，连续下载采样直接交给已有的进度条。
const ProgressById = createContext<Record<string, JobProgress>>({})

function LiveProgress({ id }: { id: string }) {
  const progress = useContext(ProgressById)[id]
  return <InstanceJobProgress progress={progress} />
}

interface InstanceRowsProps extends Pick<InstanceTableProps,
  'instances' | 'selectedId' | 'selectedRows' | 'onSelectInstance' | 'onSelectedRowsChange'> {
  columns: ColumnsType<ServerInstance>
  activeProgressIds: string[]
}

const InstanceRows = memo(function InstanceRows({
  instances, columns, selectedId, selectedRows, onSelectInstance, onSelectedRowsChange, activeProgressIds,
}: InstanceRowsProps) {
  const virtual = instances.length >= VIRTUAL_TABLE_THRESHOLD
  const viewport = useRef<HTMLDivElement>(null)
  const [bodyHeight, setBodyHeight] = useState(300)
  useLayoutEffect(() => {
    const host = viewport.current
    if (!virtual || !host) return
    const header = host.querySelector('.ant-table-header')
    const body = host.querySelector<HTMLElement>('.ant-table-tbody-virtual-holder')
    const content = body?.firstElementChild
    // 拖到末尾后新挂载的进度行会改变总高度。只在原来已抵达底部时跟随。
    let atEnd = false
    const rememberEnd = () => {
      atEnd = !!body && body.scrollTop > 0 && body.scrollHeight - body.clientHeight - body.scrollTop <= 1
    }
    const measure = () => setBodyHeight(Math.max(50, host.clientHeight - (header?.clientHeight ?? 36)))
    measure()
    const observer = new ResizeObserver(() => {
      measure()
      if (atEnd && body) body.scrollTop = body.scrollHeight
    })
    observer.observe(host)
    if (header) observer.observe(header)
    if (content) observer.observe(content)
    body?.addEventListener('scroll', rememberEnd, { passive: true })
    return () => {
      observer.disconnect()
      body?.removeEventListener('scroll', rememberEnd)
    }
  }, [virtual])

  // 默认估算行高小于双行版本栏的实际高度，直接拖到底时会少显示最后几行。
  const viewportProps = virtual
    ? { virtual: true, listItemHeight: 49, scroll: { x: 978, y: bodyHeight, scrollToFirstRowOnChange: true } }
    : { sticky: true }
  return (
    <div className={`instance-table-viewport${virtual ? ' instance-table-viewport--virtual' : ''}`} ref={viewport}>
      <Table
        rowKey="id"
        columns={columns}
        dataSource={instances}
        sortDirections={['ascend', 'descend', 'ascend']}
        locale={{ emptyText: <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="尚未创建服务器实例" /> }}
        pagination={false}
        size="small"
        tableLayout="fixed"
        rowHoverable={false}
        {...viewportProps}
        expandable={{
          expandedRowKeys: activeProgressIds,
          expandedRowRender: (item) => <LiveProgress id={item.id} />,
          rowExpandable: (item) => item.status === 'updating',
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
          'aria-current': item.id === selectedId ? 'true' : undefined,
          onClick: () => onSelectInstance(item.id),
        })}
      />
    </div>
  )
}, (a, b) => a.instances === b.instances && a.columns === b.columns
  && a.selectedId === b.selectedId && a.selectedRows === b.selectedRows
  && a.onSelectInstance === b.onSelectInstance && a.onSelectedRowsChange === b.onSelectedRowsChange
  && a.activeProgressIds.length === b.activeProgressIds.length
  && a.activeProgressIds.every((id, i) => id === b.activeProgressIds[i]))

export default memo(function InstanceTable({
  instances,
  steamCmdPath,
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
  const [pluginInstanceId, setPluginInstanceId] = useState<string | null>(null)
  const [duplicateSourceId, setDuplicateSourceId] = useState<string | null>(null)
  const duplicateSource = instances.find(item => item.id === duplicateSourceId)
  const pluginInstance = instances.find(item => item.id === pluginInstanceId && item.serverApiInstalled)
  const { officialLabel, builds, refreshVersions } = useServerVersions(instances, steamCmdPath)
  const nameCollator = useMemo(() => new Intl.Collator(language, { numeric: true, sensitivity: 'base' }), [language])

  // 点击时按 ID 获取最新资料，内存和人数变化时无需重建整列菜单。
  const latest = useRef(instances)
  useLayoutEffect(() => { latest.current = instances }, [instances])
  const handleAction = useCallback((id: string, key: string) => {
    const item = latest.current.find(row => row.id === id)
    if (!item) return
    switch (key) {
      case 'start': return onStartInstance(item)
      case 'stop': return onStopInstance(item)
      case 'install': return onInstallInstance(item)
      case 'deploy-api': return onDeployApi(item)
      case 'api-plugins': return setPluginInstanceId(id)
      case 'backup': return onCreateBackup(item)
      case 'folder': return onOpenDirectory(item)
      case 'rcon': return onOpenRcon(item)
      case 'edit': return onSelectInstance(id)
      case 'duplicate': return setDuplicateSourceId(id)
      case 'delete': return onDeleteInstance(item)
    }
  }, [onStartInstance, onStopInstance, onInstallInstance, onDeployApi, onCreateBackup,
    onOpenDirectory, onOpenRcon, onSelectInstance, onDeleteInstance])

  const columns: ColumnsType<ServerInstance> = useMemo(() => [
    {
      title: '实例名称',
      dataIndex: 'name',
      shouldCellUpdate: (a, b) => a.name !== b.name,
      width: 112,
      sorter: (a, b) => nameCollator.compare(a.name, b.name),
      render: (name: string) => (
        <div className="instance-name">
          <span className="instance-status-light" aria-hidden="true" />
          <strong>{name}</strong>
        </div>
      ),
    },
    {
      title: '地图', dataIndex: 'map', width: 118,
      render: (_, instance) => {
        const { name, glyph } = getInstanceMapDisplay(instance, language)
        return <span className="map-name"><b>{glyph}</b>{name}</span>
      },
    },
    { title: '模式', dataIndex: 'mode', width: 48, shouldCellUpdate: (a, b) => a.mode !== b.mode },
    {
      title: '状态',
      dataIndex: 'status',
      shouldCellUpdate: (a, b) => a.status !== b.status,
      width: 86,
      render: (status: ServerStatus) => {
        const meta = statusMeta(status)
        return <Tag color={meta.color}>{meta.text}</Tag>
      },
    },
    {
      title: '服务端版本（本机 / 官服）',
      dataIndex: 'serverVersion',
      width: 172,
      render: (_, item) => {
        const report = builds?.instances[item.id]
        const local = report?.installPath === item.installPath ? report : undefined
        return <ServerVersionCell status={item.status} serverVersion={item.serverVersion} versionState={item.versionState}
          serverApiInstalled={item.serverApiInstalled} serverApiVersion={item.serverApiVersion}
          officialLabel={officialLabel} buildState={local?.state} buildId={local?.buildId}
          publicBuildId={builds?.publicBuildId} error={builds?.error} />
      },
    },
    {
      title: '游戏端口',
      dataIndex: 'gamePort',
      shouldCellUpdate: (a, b) => a.gamePort !== b.gamePort,
      width: 96,
      sorter: (a, b) => a.gamePort - b.gamePort,
      render: (port: number) => <span className="mono-text">{port}</span>,
    },
    {
      title: <span title="服务端游戏进程当前占用的物理内存（工作集）">内存占用</span>,
      dataIndex: 'memoryUsageBytes',
      shouldCellUpdate: (a, b) => a.memoryUsageBytes !== b.memoryUsageBytes,
      width: 94,
      sorter: (a, b) => (a.memoryUsageBytes ?? -1) - (b.memoryUsageBytes ?? -1),
      render: (bytes: ServerInstance['memoryUsageBytes']) => <span className="mono-text">{formatBytes(bytes)}</span>,
    },
    {
      title: '玩家数 / 上限',
      dataIndex: 'players',
      shouldCellUpdate: (a, b) => a.players !== b.players || a.maxPlayers !== b.maxPlayers,
      width: 108,
      sorter: (a, b) => a.players - b.players,
      render: (_, item) => <div className="player-cell"><span>{item.players} / {item.maxPlayers}</span><Progress percent={item.maxPlayers > 0 ? item.players / item.maxPlayers * 100 : 0} showInfo={false} size="small" strokeColor="#16cc79" railColor="#152838" /></div>,
    },
    {
      title: '操作',
      width: 108,
      render: (_, item) => (
        <InstanceActions id={item.id} name={item.name} status={item.status}
          serverApiInstalled={item.serverApiInstalled} onAction={handleAction} />
      ),
    },
  ], [builds, language, nameCollator, officialLabel, handleAction])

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
            refreshVersions()
            onRefreshStatus()
          }}>刷新列表</Button>
        </Space>
      </div>
      <ProgressById.Provider value={jobProgress}>
        <InstanceRows instances={instances} columns={columns} activeProgressIds={activeProgressIds}
          selectedId={selectedId} selectedRows={selectedRows} onSelectInstance={onSelectInstance}
          onSelectedRowsChange={onSelectedRowsChange} />
      </ProgressById.Provider>
      {pluginInstance && <Suspense fallback={null}>
        <ApiPluginManager key={pluginInstance.id} instances={[pluginInstance]} onClose={() => setPluginInstanceId(null)} />
      </Suspense>}
      {duplicateSource && <Suspense fallback={null}>
        <DuplicateInstanceDialog key={duplicateSource.id} source={duplicateSource} onClose={() => setDuplicateSourceId(null)} />
      </Suspense>}
    </section>
  )
})

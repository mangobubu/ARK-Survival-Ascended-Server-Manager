import { DatabaseOutlined, DeleteOutlined, ExportOutlined, FolderOpenOutlined, ImportOutlined } from '@ant-design/icons'
import { Button } from 'antd'
import { isInstanceInactive } from './appShell'
import type { ServerInstance } from './types'

interface QuickActionsProps {
  instancesCount: number
  selected: ServerInstance | undefined
  selectedRowsCount: number
  onImportConfig: () => void
  onImportProfiles: () => void
  onExportSelected: () => void
  onExportAll: () => void
  onCreateSelectedBackup: () => void
  onOpenSelectedDirectory: () => void
  onDeleteSelected: () => void
}

export function QuickActions({
  instancesCount,
  selected,
  selectedRowsCount,
  onImportConfig,
  onImportProfiles,
  onExportSelected,
  onExportAll,
  onCreateSelectedBackup,
  onOpenSelectedDirectory,
  onDeleteSelected,
}: QuickActionsProps) {
  return (
    <section className="surface quick-actions">
      <div className="quick-actions__title">快捷操作</div>
      <div className="quick-actions__buttons">
        <Button icon={<ImportOutlined />} onClick={onImportConfig}>导入实例配置</Button>
        <Button icon={<FolderOpenOutlined />} onClick={onImportProfiles}>批量导入 .profile</Button>
        <Button className="green-button" icon={<ExportOutlined />} disabled={selectedRowsCount === 0} onClick={onExportSelected}>导出所选实例</Button>
        <Button className="gold-button" icon={<DatabaseOutlined />} disabled={instancesCount === 0} onClick={onExportAll}>导出整个集群</Button>
        <Button icon={<DatabaseOutlined />} disabled={!selected} onClick={onCreateSelectedBackup}>创建所选备份</Button>
        <Button icon={<FolderOpenOutlined />} disabled={!selected} onClick={onOpenSelectedDirectory}>打开实例目录</Button>
        <Button danger icon={<DeleteOutlined />} disabled={!selected || !isInstanceInactive(selected.status)} onClick={onDeleteSelected}>删除所选实例</Button>
      </div>
    </section>
  )
}

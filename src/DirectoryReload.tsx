import { useEffect, useMemo, useState } from 'react'
import { Alert, Button, Checkbox, Empty, List, Modal, Spin, Tag } from 'antd'
import { FolderOpenOutlined } from '@ant-design/icons'
import { readServerDirectoryConfig } from './backendApi'
import { compareDirectory, type ReloadDraft } from './directoryReloadDiff'
import type { ImportedServerConfigPreview, ModItem, ServerConfig, ServerInstance } from './types'

interface Props extends ReloadDraft {
  instance: Pick<ServerInstance, 'map' | 'mapCode' | 'installPath'>
  disabled: boolean
  onAdopt: (config: ServerConfig, mods: ModItem[]) => void
}

function ReloadPreview({ instance, config, baseline, mods, savedMods, disabled, onAdopt, close }: Props & { close: () => void }) {
  const [preview, setPreview] = useState<ImportedServerConfigPreview | null>(null)
  const [error, setError] = useState('')
  const [accepted, setAccepted] = useState<string[]>([])

  useEffect(() => {
    let active = true
    readServerDirectoryConfig(instance.installPath)
      .then(result => { if (active) setPreview(result) })
      .catch(reason => { if (active) setError(String(reason)) })
    return () => { active = false }
  }, [instance.installPath])

  const diff = useMemo(
    () => preview && compareDirectory(preview, { config, baseline, mods, savedMods }, instance),
    [preview, config, baseline, mods, savedMods, instance],
  )
  const selected = diff?.changes.filter(change => !change.conflict || accepted.includes(change.key)) ?? []

  function adopt() {
    if (!diff) return
    const edited = { ...config, preservedIni: diff.preserved }
    for (const { key } of selected) {
      if (key !== 'activeMods') Object.assign(edited, { [key]: diff.next[key] })
    }
    onAdopt(edited, selected.some(change => change.key === 'activeMods') ? diff.mods : mods)
    close()
  }

  return (
    <Modal
      open title="从目录重读" width={740} onCancel={close} onOk={adopt}
      okText="采用并自动保存" cancelText="取消"
      okButtonProps={{ disabled: disabled || (!selected.length && !diff?.rawChanged) }}
    >
      <p>{instance.installPath}</p>
      {error && <Alert type="error" showIcon title={error} />}
      {!error && !diff && <Spin />}
      {!!preview?.warnings.length && <Alert type="warning" showIcon title={preview.warnings.join('、')} />}
      {diff && (
        <div style={{ maxHeight: '50vh', overflow: 'auto' }}>
          {diff.changes.map(change => (
            <div key={change.key} style={{ padding: '6px 0' }}>
              <Tag>{change.kind}</Tag> <strong>{change.key}</strong>　{change.detail}
              {change.conflict && (
                <Checkbox
                  checked={accepted.includes(change.key)}
                  onChange={event => setAccepted(current => event.target.checked
                    ? [...current, change.key] : current.filter(key => key !== change.key))}
                >
                  用磁盘值替换此项草稿
                </Checkbox>
              )}
            </div>
          ))}
          {diff.raw.length > 0 && (
            <List
              size="small" header="未结构化的 INI 配置" dataSource={diff.raw}
              pagination={diff.raw.length > 50 ? { pageSize: 50 } : false}
              renderItem={change => <List.Item key={change.id}><span><Tag>{change.kind}</Tag> {change.label}</span></List.Item>}
            />
          )}
          {diff.rawChanged && !diff.raw.length && <p>已保留的配置节或赋值行发生变化。</p>}
          {!diff.changes.length && !diff.rawChanged && <Empty description="目录配置与当前草稿一致" />}
        </div>
      )}
    </Modal>
  )
}

export default function DirectoryReload(props: Props) {
  const [open, setOpen] = useState(false)
  return (
    <>
      <Button icon={<FolderOpenOutlined />} disabled={props.disabled} onClick={() => setOpen(true)}>从目录重读</Button>
      {open && <ReloadPreview {...props} close={() => setOpen(false)} />}
    </>
  )
}

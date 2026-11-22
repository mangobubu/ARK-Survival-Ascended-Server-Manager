import { useState } from 'react'
import { Input, Modal, Typography } from 'antd'

interface ManualModDialogProps {
  existingIds: ReadonlySet<string>
  onAdd: (ids: string[]) => void
  onCancel: () => void
}

function normalizeModId(id: string) {
  return id.trim().replace(/^0+(?=\d)/, '')
}

export default function ManualModDialog({ existingIds, onAdd, onCancel }: ManualModDialogProps) {
  const [input, setInput] = useState('')
  const ids = [...new Set(input.split(',').map(normalizeModId).filter(Boolean))]
  const existing = new Set(Array.from(existingIds, normalizeModId))
  const invalidId = ids.find(id => !/^[1-9]\d*$/.test(id))
  const newIds = ids.filter(id => !existing.has(id))
  const canAdd = !invalidId && newIds.length > 0
  const allAlreadyAdded = ids.length > 0 && newIds.length === 0

  return (
    <Modal
      open
      centered
      title="按 ID 添加 MOD"
      onCancel={onCancel}
      onOk={() => { if (canAdd) onAdd(newIds) }}
      cancelText="取消"
      okText={canAdd ? `添加 ${newIds.length} 个 MOD` : '添加 MOD'}
      okButtonProps={{ disabled: !canAdd }}
    >
      <div className="curseforge-mod-dialog__body">
        <label htmlFor="manual-mod-ids">CurseForge 项目 ID，多个 ID 用英文逗号分隔</label>
        <Input.TextArea
          id="manual-mod-ids"
          autoFocus
          autoSize={{ minRows: 2, maxRows: 5 }}
          placeholder="例如 947033,928708"
          value={input}
          onChange={event => setInput(event.target.value)}
          status={invalidId ? 'error' : undefined}
          aria-invalid={!!invalidId}
          aria-describedby={invalidId || allAlreadyAdded ? 'manual-mod-feedback' : undefined}
        />
        {invalidId ? (
          <Typography.Text id="manual-mod-feedback" type="danger" role="alert">
            请检查「{invalidId}」，项目 ID 必须是正整数。
          </Typography.Text>
        ) : allAlreadyAdded && (
          <Typography.Text id="manual-mod-feedback" type="secondary" role="status">
            这些 MOD 已在加载列表中。
          </Typography.Text>
        )}
        <Typography.Text type="secondary">
          在「全局设置 → CurseForge 接入」填写 API Key 后，即可在这里直接浏览和搜索 MOD。
        </Typography.Text>
      </div>
    </Modal>
  )
}

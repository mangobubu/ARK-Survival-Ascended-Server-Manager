import { useState } from 'react'
import { Alert, Form, Input, Modal, Typography } from 'antd'
import { duplicateInstance } from './backendApi'
import HostDirectoryInput from './HostDirectoryInput'
import ServerMapSelect, { mapSelectionRules } from './ServerMapSelect'
import type { MapSelection, ServerInstance } from './types'

interface DuplicateInstanceFields {
  name: string
  map: MapSelection
  installPath: string
}

export default function DuplicateInstanceDialog({ source, onClose }: { source: ServerInstance; onClose: () => void }) {
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState('')

  const submit = async ({ name, map, installPath }: DuplicateInstanceFields) => {
    setSubmitting(true)
    setError('')
    try {
      await duplicateInstance(source.id, name.trim(), map, installPath.trim())
      onClose()
    } catch (err) {
      setError(String(err))
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <Modal
      open
      title={`复制实例 · ${source.name}`}
      okText="复制实例"
      cancelText="取消"
      confirmLoading={submitting}
      cancelButtonProps={{ disabled: submitting }}
      okButtonProps={{ form: 'duplicate-instance-form', htmlType: 'submit' }}
      onCancel={() => { if (!submitting) onClose() }}
    >
      <Typography.Paragraph type="secondary">
        沿用源实例已保存的配置和 MOD。游戏端口和 RCON 端口按新增实例规则自动分配。
      </Typography.Paragraph>
      <Form<DuplicateInstanceFields> name="duplicate-instance-form" layout="vertical" disabled={submitting} onFinish={submit}>
        <Form.Item label="新实例名称" name="name" rules={[
          { required: true, whitespace: true, message: '请输入新实例名称' },
          { max: 28, message: '实例名称不能超过 28 个字符' },
        ]}>
          <Input aria-label="新实例名称" autoFocus maxLength={28} />
        </Form.Item>
        <Form.Item label="地图" name="map" required rules={mapSelectionRules} validateTrigger="onBlur">
          <ServerMapSelect />
        </Form.Item>
        <Form.Item
          label="实例目录"
          name="installPath"
          rules={[{ required: true, whitespace: true, message: '请输入或选择实例目录' }]}
          extra="请选择独立目录。该目录已有的 ASA 配置文件将被覆盖。"
        >
          <HostDirectoryInput purpose="instance" />
        </Form.Item>
        {error && <Alert type="error" showIcon title={error} />}
      </Form>
    </Modal>
  )
}

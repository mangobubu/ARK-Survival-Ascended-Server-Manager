import { useState } from 'react'
import { FolderOpenOutlined } from '@ant-design/icons'
import { open } from '@tauri-apps/plugin-dialog'
import { Button, Input, message } from 'antd'
import { isTauriRuntime } from './runtime'
import WebHostDirectoryPicker from './WebHostDirectoryPicker'

interface Props {
  purpose: 'cluster' | 'instance'
  id?: string
  value?: string
  onChange?: (value: string) => void
}

export default function HostDirectoryInput({ purpose, id, value = '', onChange }: Props) {
  const label = purpose === 'cluster' ? '集群共享目录' : '实例目录'
  const [pickerOpen, setPickerOpen] = useState(false)
  const [messageApi, contextHolder] = message.useMessage()

  const chooseDirectory = async () => {
    if (!isTauriRuntime()) {
      setPickerOpen(true)
      return
    }
    try {
      const directory = await open({
        directory: true,
        defaultPath: value || undefined,
        title: `选择${label}`,
      })
      if (directory) onChange?.(directory)
    } catch (error) {
      messageApi.error(`选择${label}失败：${String(error)}`)
    }
  }

  return (
    <>
      {contextHolder}
      <Input
        id={id}
        aria-label={label}
        value={value}
        onChange={(event) => onChange?.(event.target.value)}
        suffix={(
          <Button
            aria-label={`选择${label}`}
            htmlType="button"
            icon={<FolderOpenOutlined />}
            onClick={() => void chooseDirectory()}
            size="small"
            type="text"
          />
        )}
      />
      <WebHostDirectoryPicker
        purpose={purpose}
        open={pickerOpen}
        choosing={false}
        initialPath={value}
        onCancel={() => setPickerOpen(false)}
        onChoose={(directory) => {
          onChange?.(directory)
          setPickerOpen(false)
        }}
      />
    </>
  )
}

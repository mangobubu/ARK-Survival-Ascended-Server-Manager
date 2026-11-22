import { useState } from 'react'
import { FolderOpenOutlined } from '@ant-design/icons'
import { open } from '@tauri-apps/plugin-dialog'
import { Button, Input, message } from 'antd'
import { isTauriRuntime } from './runtime'
import WebHostDirectoryPicker from './WebHostDirectoryPicker'

interface Props {
  id?: string
  value?: string
  onChange?: (value: string) => void
}

export default function ClusterDirectoryInput({ id, value = '', onChange }: Props) {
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
        title: '选择集群共享目录',
      })
      if (directory) onChange?.(directory)
    } catch (error) {
      messageApi.error(`选择集群共享目录失败：${String(error)}`)
    }
  }

  return (
    <>
      {contextHolder}
      <Input
        id={id}
        aria-label="集群共享目录"
        value={value}
        onChange={(event) => onChange?.(event.target.value)}
        suffix={(
          <Button
            aria-label="选择集群共享目录"
            htmlType="button"
            icon={<FolderOpenOutlined />}
            onClick={() => void chooseDirectory()}
            size="small"
            type="text"
          />
        )}
      />
      <WebHostDirectoryPicker
        purpose="cluster"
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

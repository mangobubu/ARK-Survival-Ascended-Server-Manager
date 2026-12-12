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
  commitOnBlur?: boolean
}

export default function HostDirectoryInput({ purpose, id, value = '', onChange, commitOnBlur = false }: Props) {
  const label = purpose === 'cluster' ? '集群共享目录' : '实例目录'
  const [pickerOpen, setPickerOpen] = useState(false)
  const [typing, setTyping] = useState<string>()
  const [messageApi, contextHolder] = message.useMessage()

  function commit(directory: string) {
    setTyping(undefined)
    if (directory !== value) onChange?.(directory)
  }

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
      if (directory) commit(directory)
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
        value={typing ?? value}
        onChange={event => commitOnBlur ? setTyping(event.target.value) : onChange?.(event.target.value)}
        onBlur={() => { if (typing !== undefined) commit(typing) }}
        onPressEnter={event => { if (commitOnBlur && !event.nativeEvent.isComposing) event.currentTarget.blur() }}
        suffix={(
          <Button
            aria-label={`选择${label}`}
            htmlType="button"
            icon={<FolderOpenOutlined />}
            onMouseDown={event => { if (commitOnBlur) event.preventDefault() }}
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
          commit(directory)
          setPickerOpen(false)
        }}
      />
    </>
  )
}

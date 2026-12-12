import { CopyOutlined } from '@ant-design/icons'
import { useState } from 'react'
import { Button, Tooltip, message } from 'antd'

async function copyLogText(text: string) {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    // 局域网 HTTP 或受限 WebView 中仍可通过浏览器的 copy 事件写入纯文本。
  }

  let copied = false
  const onCopy = (event: ClipboardEvent) => {
    if (!event.clipboardData) return
    event.clipboardData.setData('text/plain', text)
    event.preventDefault()
    copied = true
  }
  document.addEventListener('copy', onCopy)
  try {
    return document.execCommand('copy') && copied
  } catch {
    return false
  } finally {
    document.removeEventListener('copy', onCopy)
  }
}

interface LogCopyButtonProps {
  logName: string
  disabled: boolean
  getText: () => string | Promise<string>
}

export default function LogCopyButton({ logName, disabled, getText }: LogCopyButtonProps) {
  const [messageApi, contextHolder] = message.useMessage()
  const [copying, setCopying] = useState(false)
  const label = `复制${logName}`

  const handleCopy = async () => {
    if (disabled || copying) return
    setCopying(true)
    try {
      if (await copyLogText(await getText())) {
        void messageApi.success(`已复制${logName}`)
        return
      }
      void messageApi.error('无法写入剪贴板，请选中日志文本后手动复制')
    } catch (error) {
      void messageApi.error(`复制失败：${String(error)}`)
    } finally {
      setCopying(false)
    }
  }

  return (
    <>
      {contextHolder}
      <Tooltip title={label}>
        <Button
          className="log-copy-button"
          size="small"
          icon={<CopyOutlined />}
          aria-label={label}
          disabled={disabled}
          loading={copying}
          onClick={handleCopy}
        />
      </Tooltip>
    </>
  )
}

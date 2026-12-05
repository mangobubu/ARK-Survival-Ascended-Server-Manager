import { CopyOutlined } from '@ant-design/icons'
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
  getText: () => string
}

export default function LogCopyButton({ logName, disabled, getText }: LogCopyButtonProps) {
  const [messageApi, contextHolder] = message.useMessage()
  const label = `复制${logName}`

  const handleCopy = async () => {
    if (await copyLogText(getText())) {
      void messageApi.success(`已复制${logName}`)
    } else {
      void messageApi.error('无法写入剪贴板，请选中日志文本后手动复制')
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
          onClick={handleCopy}
        />
      </Tooltip>
    </>
  )
}

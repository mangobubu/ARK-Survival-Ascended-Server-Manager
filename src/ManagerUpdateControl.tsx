import { useEffect, useState } from 'react'
import { ReloadOutlined } from '@ant-design/icons'
import { Button, Modal, message } from 'antd'
import { checkManagerUpdate, downloadManagerUpdate, openConfirmedManagerUpdate } from './backendApi'
import { formatBytes } from './formatBytes'
import { isTauriRuntime } from './runtime'
import { MANAGER_UPDATE_PROGRESS_EVENT, subscribeBackendEvent } from './syncEvents'
import type { ManagerUpdate, ManagerUpdateProgress } from './types'

const CHECK_INTERVAL = 60 * 60 * 1000
const RETRY_INTERVAL = 5 * 60 * 1000

type CheckStatus = 'auto' | 'manual' | 'success' | 'failed'

type UpdateState =
  | (ManagerUpdate & { phase: 'available' | 'ready' | 'confirming' | 'opening' })
  | (ManagerUpdateProgress & { phase: 'downloading' })

function DownloadProgress({ tag, downloadedBytes, totalBytes, bytesPerSecond }: ManagerUpdateProgress) {
  const complete = downloadedBytes === totalBytes
  const percent = Math.floor(downloadedBytes * 100 / totalBytes)
  return (
    <span className="manager-update-progress" title={`管理器 ${tag}`}>
      <progress aria-label={`管理器 ${tag} 下载进度`} value={downloadedBytes} max={totalBytes} />
      <strong>{percent}%</strong>
      <span>{formatBytes(downloadedBytes)} / {formatBytes(totalBytes)}</span>
      <span>{complete ? '正在校验…' : `${formatBytes(bytesPerSecond)}/s`}</span>
    </span>
  )
}

export default function ManagerUpdateControl() {
  const [state, setState] = useState<UpdateState | null>(null)
  const [checkStatus, setCheckStatus] = useState<CheckStatus>('auto')
  const [messageApi, contextHolder] = message.useMessage()
  const paused = state?.phase === 'downloading' || state?.phase === 'confirming' || state?.phase === 'opening'
  const checking = checkStatus === 'auto' || checkStatus === 'manual'

  useEffect(() => {
    if (paused) return
    if (!checking) {
      const delay = checkStatus === 'failed' ? RETRY_INTERVAL : CHECK_INTERVAL
      const timer = window.setTimeout(() => setCheckStatus('auto'), delay)
      return () => window.clearTimeout(timer)
    }

    let disposed = false
    const timer = window.setTimeout(async () => {
      try {
        const update = await checkManagerUpdate(checkStatus === 'manual')
        if (disposed) return
        setState(current => {
          if (!update) return null
          if (current?.tag === update.tag && current.totalBytes === update.totalBytes) return current
          return { ...update, phase: 'available' }
        })
        setCheckStatus('success')
      } catch (error) {
        if (disposed) return
        setCheckStatus('failed')
        if (checkStatus === 'manual') messageApi.error(`检查管理器更新失败。${String(error)}`)
        else console.warn('检查管理器更新失败，稍后重试', error)
      }
    }, 0)
    return () => {
      disposed = true
      window.clearTimeout(timer)
    }
  }, [paused, checking, checkStatus, messageApi])

  useEffect(() => subscribeBackendEvent(MANAGER_UPDATE_PROGRESS_EVENT, progress => {
    setState(current => current?.phase === 'downloading' && current.tag === progress.tag
      ? { ...progress, phase: 'downloading' }
      : current)
  }), [])

  const checkButton = (
    <Button className="manager-update-check" size="small" icon={<ReloadOutlined spin={checking} />}
      disabled={paused || checking} onClick={() => setCheckStatus('manual')}>
      检查更新
    </Button>
  )
  if (!state) return (
    <>
      {contextHolder}
      {checkButton}
      <span role="status" className={checkStatus === 'success' ? 'manager-update-current' : undefined}>
        {checking ? '正在检查…' : checkStatus === 'success' ? '当前使用最新版本' : '检查失败，请重试'}
      </span>
    </>
  )
  const { tag, totalBytes, phase } = state
  const opening = phase === 'opening'
  const startUpdate = async () => {
    if (phase === 'available') {
      setState({ tag, totalBytes, phase: 'downloading', downloadedBytes: 0, bytesPerSecond: 0 })
      try {
        await downloadManagerUpdate(tag)
      } catch (error) {
        setState({ tag, totalBytes, phase: 'available' })
        setCheckStatus('auto')
        messageApi.error(`下载管理器更新失败，请点击重试。${String(error)}`)
        return
      }
    }
    setState({ tag, totalBytes, phase: 'confirming' })
  }
  const openInstaller = async () => {
    if (phase !== 'confirming') return
    setState({ tag, totalBytes, phase: 'opening' })
    try {
      await openConfirmedManagerUpdate(tag)
      setState({ tag, totalBytes, phase: 'ready' })
      messageApi.success(`已在管理器所在主机打开 ${tag} 安装程序`)
    } catch (error) {
      setState({ tag, totalBytes, phase: 'available' })
      setCheckStatus('auto')
      messageApi.error(`打开安装程序失败。${String(error)}`)
    }
  }

  return (
    <>
      {contextHolder}
      {checkButton}
      {state.phase === 'downloading' ? <DownloadProgress {...state} /> : (
        <button className="manager-update-action" type="button" disabled={paused || checking}
          title={`管理器 ${tag} · ${formatBytes(totalBytes)}`} onClick={startUpdate}>
          {phase === 'available' ? '有更新版本，点击更新' : '已下载，点击更新'}
        </button>
      )}
      <Modal
        open={phase === 'confirming' || opening}
        title={`是否更新管理器至 ${tag}？`}
        okText="确定更新"
        cancelText="稍后再说"
        confirmLoading={opening}
        cancelButtonProps={{ disabled: opening }}
        onOk={openInstaller}
        onCancel={() => { if (!opening) setState({ tag, totalBytes, phase: 'ready' }) }}
      >
        更新包已下载并通过校验。{isTauriRuntime()
          ? '确认后将打开安装程序，请按照向导完成更新。'
          : '确认后将在管理器所在的 Windows 主机上打开安装程序，请前往该主机完成更新。'}
      </Modal>
    </>
  )
}

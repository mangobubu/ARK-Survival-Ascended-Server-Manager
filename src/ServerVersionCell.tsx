import { memo, useCallback, useEffect, useRef, useState } from 'react'
import { Tooltip } from 'antd'
import { formatServerVersion } from './appShell'
import { getOfficialServerVersion, getSteamBuildStatus } from './backendApi'
import type { ServerInstance, SteamBuildReport } from './types'

export function useServerVersions(instances: ServerInstance[], steamCmdPath: string) {
  const hasInstances = instances.length > 0
  const [official, setOfficial] = useState({ version: '', unavailable: false })
  const [builds, setBuilds] = useState<SteamBuildReport | null>(null)
  const inFlight = useRef(false)
  const refreshOfficial = useCallback(async () => {
    if (inFlight.current || !hasInstances) return
    inFlight.current = true
    try {
      const version = await getOfficialServerVersion()
      setOfficial(last => last.version === version && !last.unavailable ? last : { version, unavailable: false })
    } catch {
      setOfficial(last => last.unavailable ? last : { ...last, unavailable: true })
    } finally {
      inFlight.current = false
    }
  }, [hasInstances])

  const requestId = useRef(0)
  const refreshBuilds = useCallback(async (refresh = false) => {
    if (!hasInstances) return
    const id = ++requestId.current
    if (refresh) setBuilds(null)
    try {
      const report = await getSteamBuildStatus(refresh)
      if (id === requestId.current) setBuilds(report)
    } catch (error) {
      if (id === requestId.current) setBuilds({ publicBuildId: null, error: String(error), instances: {} })
    }
  }, [hasInstances])

  useEffect(() => {
    if (!hasInstances) return
    void refreshOfficial()
    const timer = window.setInterval(() => { if (!document.hidden) void refreshOfficial() }, 60_000)
    return () => window.clearInterval(timer)
  }, [hasInstances, refreshOfficial])

  // 安装结束或更换目录后重读清单。玩家数、内存等高频变化无需触发检查。
  const key = JSON.stringify(instances.map(item => [
    item.id, item.installPath, item.serverVersion, item.status === 'updating' || item.status === 'queued',
  ]))
  useEffect(() => {
    if (!hasInstances) return
    void refreshBuilds()
    const timer = window.setInterval(() => { if (!document.hidden) void refreshBuilds() }, 60_000)
    return () => {
      window.clearInterval(timer)
      requestId.current++
    }
  }, [hasInstances, key, steamCmdPath, refreshBuilds])

  const officialLabel = official.version
    ? official.version + (official.unavailable ? '（缓存）' : '')
    : (official.unavailable ? '暂不可用' : '查询中')
  return {
    officialLabel, builds,
    refreshVersions: () => {
      void refreshOfficial()
      void refreshBuilds(true)
    },
  }
}

const labels = {
  current: 'Steam 已是最新',
  updateAvailable: 'Steam 有更新',
  unverified: '本机待校验',
  notInstalled: '可安装',
  unavailable: 'Steam 查询失败',
  checking: 'Steam 查询中',
  updating: '等待校验结果',
}

interface VersionCellProps extends Pick<ServerInstance,
  'status' | 'serverVersion' | 'versionState' | 'serverApiInstalled' | 'serverApiVersion'> {
  officialLabel: string
  buildState?: SteamBuildReport['instances'][string]['state']
  buildId?: number | null
  publicBuildId?: number | null
  error?: string | null
}

export const ServerVersionCell = memo(function ServerVersionCell({
  officialLabel, buildState, buildId, publicBuildId, error, ...item
}: VersionCellProps) {
  const state = item.status === 'updating' || item.status === 'queued'
    ? 'updating'
    : buildState ?? (error ? 'unavailable' : 'checking')
  const installed = state === 'notInstalled' ? '未安装' : formatServerVersion(item.serverVersion, buildState ? undefined : item.versionState)
  const api = item.serverApiVersion ? formatServerVersion(item.serverApiVersion) : '版本未识别'
  const detail = (
    <div className="version-detail">
      <div>本机版本　{installed}</div>
      <div>官服版本　{officialLabel}</div>
      <div>本机 BuildID　{buildId ?? '未识别'}</div>
      <div>Steam 公开 BuildID　{publicBuildId ?? '—'}</div>
      {item.serverApiInstalled && <div>ASA Server API　{api}</div>}
      {state === 'current' && <div>本机构建与 Steam 公开分支一致，官服版本仅供参考。</div>}
      {state === 'unverified' && <div>安装清单缺失或不完整，可通过「更多 → 安装/更新」校验。</div>}
      {state === 'updateAvailable' && <div>构建不同，停服后可通过「更多 → 安装/更新」更新。</div>}
      {error && <div>{error}</div>}
    </div>
  )
  return (
    <Tooltip title={detail} trigger={['hover', 'focus']}>
      <div className="mono-text instance-version" tabIndex={0}>
        <div>{installed} / {officialLabel}</div>
        <div className="instance-version-meta">
          <span data-build-state={state}>{labels[state]}</span>
          {item.serverApiInstalled && <span>API {api}</span>}
        </div>
      </div>
    </Tooltip>
  )
})

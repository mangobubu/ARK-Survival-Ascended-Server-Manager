import { useEffect, useState } from 'react'
import { ReloadOutlined } from '@ant-design/icons'
import { Button, Select, Space, Typography } from 'antd'
import { listHostNetworkInterfaces } from './backendApi'
import type { HostNetworkInterface } from './types'

interface Props {
  label: string
  value?: string | null
  onChange: (value: string) => void
}

type AddressOption = { value: string; label: string; disabled?: boolean }

function addressOptions(interfaces: HostNetworkInterface[]): AddressOption[] {
  const namesByAddress = new Map<string, string[]>()
  const unassigned: AddressOption[] = []
  for (const { name, connected, addresses } of interfaces) {
    if (!addresses.length) {
      unassigned.push({ value: `adapter:${name}`, label: `${name}（未分配 IP）`, disabled: true })
    }
    for (const address of addresses) {
      const names = namesByAddress.get(address) ?? []
      names.push(connected ? name : `${name}（未连接）`)
      namesByAddress.set(address, names)
    }
  }
  const assigned = Array.from(namesByAddress, ([value, names]) => ({ value, label: `${value} · ${names.join('、')}` }))
  return [...assigned, ...unassigned]
}

// 旧配置可能使用大写或未压缩的 IPv6。仅在比较时规范化，保留原配置文本。
function addressKey(address: string) {
  if (!address.includes(':')) return address
  try {
    return new URL(`http://[${address}]/`).hostname
  } catch {
    return address
  }
}

export default function HostNetworkAddressSelect({ label, value, onChange }: Props) {
  const [interfaces, setInterfaces] = useState<HostNetworkInterface[] | null>(null)
  const [error, setError] = useState('')
  const [revision, setRevision] = useState(0)

  useEffect(() => {
    let active = true
    setInterfaces(null)
    setError('')
    void listHostNetworkInterfaces().then(result => {
      if (active) setInterfaces(result)
    }).catch(reason => {
      if (active) setError(reason instanceof Error ? reason.message : String(reason))
    })
    return () => { active = false }
  }, [revision])

  const options = addressOptions(interfaces ?? [])
  let selected = value || undefined
  if (selected && interfaces) {
    const key = addressKey(selected)
    const match = options.find(option => !option.disabled && addressKey(option.value) === key)
    if (match) selected = match.value
    else options.unshift({ value: selected, label: `${selected}（当前主机未检测到）`, disabled: true })
  }
  const loading = !interfaces && !error

  return <>
    <Space.Compact block>
      <Select<string>
        aria-label={label} style={{ flex: 1, minWidth: 0 }} value={selected}
        placeholder="沿用游戏默认" notFoundContent="主机上没有可选的 IP"
        virtual={false} disabled={!interfaces} options={options} onChange={onChange}
      />
      <Button aria-label="刷新网卡列表" title="刷新网卡列表" style={{ height: 'auto' }} icon={<ReloadOutlined />} loading={loading}
        onClick={() => setRevision(current => current + 1)} />
    </Space.Compact>
    {error && <Typography.Text type="danger" role="alert">{error}</Typography.Text>}
  </>
}

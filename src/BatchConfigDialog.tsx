import { useLayoutEffect, useRef, useState } from 'react'
import { CloseOutlined, InfoCircleOutlined, PlusOutlined } from '@ant-design/icons'
import { Alert, Button, ConfigProvider, Empty, Input, InputNumber, Modal, Select, Space, Tag, Tooltip, Typography } from 'antd'
import type { SelectProps } from 'antd'
import { batchSaveInstanceConfig, type BatchOutcome } from './backendApi'
import { iniFields } from './asaIniFields'
import commonFields from './commonConfigFields.json'
import BatchResults from './BatchResults'
import type { ServerConfig, ServerInstance } from './types'

type Value = string | number | boolean | null
interface Parameter {
  key: keyof ServerConfig
  label: string
  group: string
  kind: string
  tip?: string
  ini?: string
  min?: number
  max?: number
  step?: number
  integer?: boolean
  positive?: boolean
  addonAfter?: string
  options?: SelectProps['options']
}

const parameters: Parameter[] = [
  ...Object.entries(commonFields).map(([key, field]) => ({ ...field, key: key as keyof typeof commonFields })),
  ...iniFields.filter(({ spec }) => !spec.maps && ['ServerSettings', 'ShooterGameMode', 'MessageOfTheDay'].includes(spec.section))
    .map(({ key, kind, spec }) => ({
      ...spec, key, tip: spec.help + (spec.asaUnverified ? ' Wiki 尚未标注该 INI 项在 ASA 的适用性。' : ''),
      kind: kind === 'booleans' ? 'boolean' : kind === 'numbers' ? 'number' : 'text',
    })),
]

const options = parameters.map(field => ({
  field, value: field.key, label: `${field.label} · ${field.group}`,
  search: [field.label, field.group, field.key, field.ini, field.tip].join(' '),
}))

function valueControl(field: Parameter, value: Value | undefined, change: (value?: Value) => void) {
  const { label, kind, min = 0, max, integer, step, key } = field
  if (kind === 'boolean') {
    return <Select aria-label={label} placeholder="请选择" value={value == null ? undefined : value ? 'on' : 'off'}
      options={[{ value: 'on', label: key === 'pve' ? 'PvE' : '开启' }, { value: 'off', label: key === 'pve' ? 'PvP' : '关闭' }]}
      onChange={v => change(v === 'on')} />
  }
  if (kind === 'choice') return <Select<string> aria-label={label} placeholder="请选择" value={typeof value === 'string' ? value : undefined}
    labelRender={key === 'activeEvent' ? ({ value }) => value || '不启用' : undefined}
    options={field.options} popupMatchSelectWidth={false} onChange={change} />
  if (kind === 'time') return <Input aria-label={label} type="time" value={String(value ?? '')} onChange={event => change(event.target.value || undefined)} />
  if (kind === 'text') return <Input.TextArea aria-label={label} autoSize={{ minRows: 2, maxRows: 4 }} placeholder="输入登录公告"
    value={String(value ?? '').replace(/\\n/g, '\n')} onChange={event => change(event.target.value.replace(/\r\n?|\n/g, '\\n') || undefined)} />
  return <InputNumber aria-label={label} placeholder={field.positive ? '大于 0' : max == null ? `最小 ${min}` : `${min} – ${max}`}
    value={typeof value === 'number' ? value : null} min={min} max={max} step={step ?? (integer ? 1 : 0.0001)}
    precision={integer ? 0 : undefined} suffix={field.addonAfter} onChange={v => change(v ?? undefined)} />
}

export default function BatchConfigDialog({ instances, onClose, onSaved }: {
  instances: ServerInstance[]
  onClose: () => void
  onSaved: (ids: string[]) => void
}) {
  const [edits, setEdits] = useState<Map<Parameter, Value | undefined>>(new Map())
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [outcomes, setOutcomes] = useState<BatchOutcome[]>([])
  const editList = useRef<HTMLDivElement>(null)
  const scrollToAdded = useRef(false)
  useLayoutEffect(() => {
    if (scrollToAdded.current && editList.current) editList.current.scrollTop = editList.current.scrollHeight
    scrollToAdded.current = false
  }, [edits.size])
  const complete = outcomes.length > 0
  const entries = [...edits]
  const invalid = entries.some(([field, value]) => value === undefined || (typeof value === 'number' &&
    (value < (field.min ?? 0) || value > (field.max ?? Infinity) || (field.positive && value <= 0))))
  function update(field: Parameter, value?: Value) {
    setEdits(current => new Map(current).set(field, value))
    setError('')
  }
  async function submit(ids: string[]) {
    setSaving(true)
    setError('')
    try {
      const patch = Object.fromEntries(entries.map(([field, value]) => [field.key, value]))
      const results = await batchSaveInstanceConfig(ids, patch)
      setOutcomes([...outcomes.filter(item => item.ok), ...results])
      onSaved(results.filter(item => item.ok).map(item => item.instanceId))
    } catch (reason) {
      setError(reason instanceof Error ? reason.message : String(reason))
    } finally { setSaving(false) }
  }
  const failedIds = outcomes.filter(item => !item.ok).map(item => item.instanceId)
  return <Modal open centered width={760} title={`批量修改实例参数 · ${instances.length} 台`}
    onCancel={onClose} closable={!saving} mask={{ closable: false }} keyboard={!saving}
    footer={<Space>
      <Button disabled={saving} onClick={onClose}>{complete ? '完成' : '取消'}</Button>
      {complete ? failedIds.length > 0 && <Button type="primary" loading={saving} onClick={() => void submit(failedIds)}>
        重试失败的 {failedIds.length} 台
      </Button> : <Button type="primary" loading={saving} disabled={!edits.size || invalid || !instances.length}
        onClick={() => void submit(instances.map(item => item.id))}>应用 {edits.size} 项修改</Button>}
    </Space>}>
    <div className="batch-config">
      <div className="batch-targets themed-scrollbar">
        {instances.map(item => <Tag key={item.id}>{item.name}</Tag>)}
      </div>
      {complete ? <BatchResults instances={instances} outcomes={outcomes} /> : <>
        <Typography.Text type="secondary">
          只修改下方添加的参数。实例名称、端口、目录、地图和密码等单独设置。运行中的实例需重启后生效。
        </Typography.Text>
        <Select<keyof ServerConfig | null, typeof options[number]> aria-label="添加参数" prefix={<PlusOutlined />}
          placeholder="搜索并添加参数，例如经验倍率、最大玩家或登录公告"
          value={null} disabled={saving} showSearch={{ optionFilterProp: 'search' }}
          options={options.filter(option => !edits.has(option.field))}
          onSelect={(_, option) => { scrollToAdded.current = true; update(option.field) }} />
        <ConfigProvider componentDisabled={saving}>
          <div ref={editList} className="batch-config__edits themed-scrollbar">
            {!edits.size && <Empty image={Empty.PRESENTED_IMAGE_SIMPLE} description="添加参数后，在这里设置新值" />}
            {entries.map(([field, value]) => <div key={field.key} className="batch-config__row">
              <div>
                <strong>{field.label}</strong> {field.tip && <Tooltip title={field.tip}><InfoCircleOutlined /></Tooltip>}
                <div><Typography.Text type="secondary">{field.ini ?? field.key}</Typography.Text></div>
              </div>
              <div className="batch-config__value">
                {value === null ? <Tag color="blue">沿用游戏默认</Tag> : valueControl(field, value, v => update(field, v))}
                {field.ini && <Button type="link" size="small" onClick={() => update(field, value === null ? undefined : null)}>
                  {value === null ? '设置新值' : '恢复默认'}
                </Button>}
              </div>
              <Button type="text" aria-label={`移除${field.label}`} icon={<CloseOutlined />}
                onClick={() => setEdits(current => { const next = new Map(current); next.delete(field); return next })} />
            </div>)}
          </div>
        </ConfigProvider>
      </>}
      {error && <Alert type="error" showIcon title={error} />}
    </div>
  </Modal>
}

import { Button, Input, InputNumber, Segmented, Select, Switch } from 'antd'
import { memo, type ReactNode } from 'react'
import { iniFields, iniFieldVisible, type InstanceMap } from './asaIniFields'
import { Field, NumberField } from './configPanelLayout'
import commonFields from './commonConfigFields.json'
import HostNetworkAddressSelect from './HostNetworkAddressSelect'
import type { ServerConfig } from './types'

type Change = <K extends keyof ServerConfig>(key: K, value: ServerConfig[K]) => void

// 单实例与批量面板共用标签、提示、范围和选项。返回 Field 元素以保留配置搜索。
export function renderCommonField(config: ServerConfig, onChange: Change) {
  return (key: keyof typeof commonFields, disabled = false, tip?: string) => {
    const field = commonFields[key]
    const value = config[key]
    let control: ReactNode
    if (key === 'pve') {
      control = <Segmented value={value ? 'pve' : 'pvp'} onChange={v => onChange(key, v === 'pve')}
        options={[{ label: 'PvE', value: 'pve' }, { label: 'PvP', value: 'pvp' }]} />
    } else if (key === 'restartTime') {
      control = <Input type="time" value={config[key]} onChange={e => onChange(key, e.target.value)} />
    } else if ('min' in field) {
      control = <NumberField value={Number(value)} min={field.min} max={field.max} step={field.step}
        addonAfter={'addonAfter' in field ? field.addonAfter : undefined}
        disabled={disabled} onChange={v => onChange(key, v)} />
    } else if ('options' in field) {
      control = <Select<string> value={String(value)} options={field.options} onChange={v => onChange(key, v)}
        showSearch={key === 'activeEvent' && { optionFilterProp: 'label' }} />
    } else {
      control = <Switch checked={Boolean(value)} onChange={v => onChange(key, v)} />
    }
    return <Field label={field.label} tip={tip ?? ('tip' in field ? field.tip : undefined)}>{control}</Field>
  }
}

type IniFieldGroups = Record<string, typeof iniFields>

export function groupVisibleIniFields(instance: InstanceMap) {
  const groups: IniFieldGroups = {}
  for (const field of iniFields) {
    if (!iniFieldVisible(field.spec, instance)) continue
    const group = groups[field.spec.group] ??= []
    group.push(field)
  }
  return groups
}

interface IniGroupProps {
  fields: typeof iniFields
  config: ServerConfig
  onChange: Change
}

export function renderIniFieldGroups(groups: IniFieldGroups, config: ServerConfig, onChange: Change, searching: boolean) {
  const content: Partial<Record<string, ReactNode>> = {}
  for (const [name, fields] of Object.entries(groups)) {
    const props = { fields, config, onChange }
    // 搜索需要读取字段标签和 INI 提示，平时等分组展开后再创建控件。
    content[name] = searching ? renderIniControls(props) : <IniFieldGroup {...props} />
  }
  return content
}

function renderIniControls({ fields, config, onChange }: IniGroupProps) {
  const controls: ReactNode[] = []
  for (const field of fields) {
    const { spec } = field
    const defaultText = spec.default === true ? '开启' : spec.default === false ? '关闭' : spec.default
    const inherit = defaultText == null ? '沿用游戏默认' : '沿用游戏默认（' + defaultText + '）'
    let control: ReactNode

    if (field.kind === 'booleans') {
      const value = config[field.key]
      control = <Select
        aria-label={spec.label} value={value == null ? 'inherit' : value ? 'on' : 'off'}
        options={[{ value: 'inherit', label: inherit }, { value: 'on', label: '开启' }, { value: 'off', label: '关闭' }]}
        onChange={choice => onChange(field.key, choice === 'inherit' ? null : choice === 'on')}
      />
    } else if (field.kind === 'numbers') {
      control = <InputNumber
        aria-label={spec.label} value={config[field.key] ?? null} min={spec.min ?? 0}
        step={spec.integer ? 1 : 0.0001} precision={spec.integer ? 0 : undefined}
        placeholder={spec.default == null ? '沿用游戏默认' : '默认 ' + spec.default}
        onChange={value => onChange(field.key, value)}
      />
    } else {
      const value = config[field.key]
      if (field.key === 'multiHomeAddress') {
        control = <HostNetworkAddressSelect label={spec.label} value={value} onChange={ip => onChange(field.key, ip)} />
      } else if (spec.format === 'message') {
        control = <Input.TextArea aria-label={spec.label} rows={2} placeholder="玩家登录时显示的消息"
          value={(value ?? '').replace(/\\n/g, '\n')}
          onChange={event => onChange(field.key, event.target.value.replace(/\r\n?|\n/g, '\\n'))} />
      } else {
        control = <Input aria-label={spec.label} value={value ?? ''} placeholder={spec.default?.toString() ?? '沿用游戏默认'}
          onChange={event => onChange(field.key, event.target.value)} />
      }
      control = <div>
        {control}
        {value != null && <Button size="small" type="link" onClick={() => onChange(field.key, null)}>恢复默认</Button>}
      </div>
    }

    const file = spec.section === 'ShooterGameMode' ? 'Game.ini' : 'GameUserSettings.ini'
    const section = spec.section === 'ShooterGameMode' ? '/Script/ShooterGame.ShooterGameMode' : spec.section
    const tip = file + ' [' + section + '] ' + spec.ini + '。' + spec.help + (spec.asaUnverified ? ' Wiki 尚未标注该 INI 项在 ASA 的适用性。' : '')
    controls.push(<Field key={field.key} label={spec.label} tip={tip} wide={field.kind === 'texts'}>{control}</Field>)
  }
  return controls
}

const IniFieldGroup = memo(renderIniControls)

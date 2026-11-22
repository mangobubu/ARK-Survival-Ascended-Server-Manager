import { Button, Input, InputNumber, Select } from 'antd'
import type { ReactNode } from 'react'
import { iniFields, iniFieldVisible } from './asaIniFields'
import { Field } from './configPanelLayout'
import type { ServerConfig, ServerInstance } from './types'

type Change = <K extends keyof ServerConfig>(key: K, value: ServerConfig[K]) => void

export function renderIniFieldGroups(config: ServerConfig, onChange: Change, instance: ServerInstance) {
  const groups: Partial<Record<string, ReactNode[]>> = {}
  for (const field of iniFields) {
    const { spec } = field
    if (!iniFieldVisible(spec, instance)) continue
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
      control = <div>
        {spec.format === 'message' ? (
          <Input.TextArea aria-label={spec.label} rows={2} placeholder="玩家登录时显示的消息"
            value={(value ?? '').replace(/\\n/g, '\n')}
            onChange={event => onChange(field.key, event.target.value.replace(/\r\n?|\n/g, '\\n'))} />
        ) : (
          <Input aria-label={spec.label} value={value ?? ''} placeholder={spec.default?.toString() ?? '沿用游戏默认'}
            onChange={event => onChange(field.key, event.target.value)} />
        )}
        {value != null && <Button size="small" type="link" onClick={() => onChange(field.key, null)}>恢复默认</Button>}
      </div>
    }

    const file = spec.section === 'ShooterGameMode' ? 'Game.ini' : 'GameUserSettings.ini'
    const section = spec.section === 'ShooterGameMode' ? '/Script/ShooterGame.ShooterGameMode' : spec.section
    const tip = file + ' [' + section + '] ' + spec.ini + '。' + spec.help + (spec.asaUnverified ? ' Wiki 尚未标注该 INI 项在 ASA 的适用性。' : '')
    const group = groups[spec.group] ??= []
    group.push(<Field key={field.key} label={spec.label} tip={tip} wide={field.kind === 'texts'}>{control}</Field>)
  }
  return groups
}

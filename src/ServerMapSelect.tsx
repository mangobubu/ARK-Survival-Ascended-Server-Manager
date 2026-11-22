import { DownOutlined } from '@ant-design/icons'
import { AutoComplete, Input } from 'antd'
import type { Rule } from 'antd/es/form'
import { serverMapOptions, serverMapsByCode } from './data'

export interface MapSelection {
  code: string
  kind: 'official' | 'custom' | 'fjordur'
}

const formatMapLabel = (map: { name: string; zhName: string }) => `${map.zhName}(${map.name})`
const mapChoices: { value: string; selection: MapSelection }[] = [
  ...serverMapOptions.map(map => ({ value: formatMapLabel(map), selection: { code: map.code, kind: 'official' as const } })),
  { value: '菲尤尔（自定义 ASA 地图）(Fjordur)', selection: { code: '', kind: 'fjordur' } },
  { value: '自定义', selection: { code: '', kind: 'custom' } },
]

export function mapSelectionLabel(selection?: MapSelection) {
  const preset = selection?.kind === 'official' ? serverMapsByCode.get(selection.code) : undefined
  return preset ? formatMapLabel(preset) : selection?.code ?? ''
}

export const mapSelectionRules: Rule[] = [{
  async validator(_, selection?: MapSelection) {
    if (!selection) throw new Error('请选择地图')
    const code = selection.code.trim()
    if (!code) throw new Error('请输入模组地图代号')
    if (selection.kind === 'official') return
    if (!/^[\p{L}\p{N}_./-]+$/u.test(code)) throw new Error('请输入单个关卡名或游戏资源路径')
    if (selection.kind === 'fjordur' && serverMapOptions.some(map => map.code.toLowerCase() === code.toLowerCase())) {
      throw new Error('该关卡已列在地图选项中，请选择对应地图')
    }
  },
}]

interface ServerMapSelectProps {
  id?: string
  value?: MapSelection
  onChange?: (value: MapSelection) => void
}

export default function ServerMapSelect({ value, onChange, ...fieldProps }: ServerMapSelectProps) {
  const editable = value && value.kind !== 'official'
  return (
    <AutoComplete
      {...fieldProps}
      value={mapSelectionLabel(value)}
      options={mapChoices}
      virtual={false}
      onSelect={(_, option) => onChange?.(option.selection)}
    >
      <Input
        readOnly={!editable}
        placeholder="输入模组作者提供的地图代号"
        suffix={<DownOutlined aria-hidden />}
        onChange={event => {
          if (editable) onChange?.({ ...value, code: event.target.value })
        }}
      />
    </AutoComplete>
  )
}

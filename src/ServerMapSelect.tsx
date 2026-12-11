import { DownOutlined } from '@ant-design/icons'
import { AutoComplete, Input } from 'antd'
import type { Rule } from 'antd/es/form'
import { mapSelectionError, serverMapOptions, serverMapsByCode } from './data'
import type { MapSelection } from './types'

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
    const error = mapSelectionError(selection)
    if (error) throw new Error(error)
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
      aria-label="地图"
      value={mapSelectionLabel(value)}
      options={mapChoices}
      virtual={false}
      onSelect={(_, option) => onChange?.(option.selection)}
    >
      <Input
        readOnly={!editable}
        placeholder={editable ? '输入模组作者提供的地图代号' : '请选择地图'}
        suffix={<DownOutlined aria-hidden />}
        onChange={event => {
          if (editable) onChange?.({ ...value, code: event.target.value })
        }}
      />
    </AutoComplete>
  )
}
